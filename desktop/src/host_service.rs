//! App-managed privileged helper / background service lifecycle (MIN-97).
//!
//! Golden rules for this module:
//!
//! * The ordinary UI never asks the user to open a terminal or type `sudo`,
//!   never mentions launchd/LaunchDaemon, pf, TUN or sing-box, and never shows
//!   an optimistic success. Every visible state is derived from probed facts.
//! * When facts cannot be verified the state is "needs repair / unknown", not
//!   "installed" or "stopped".
//! * System authorization is requested only through a controlled system
//!   request (`SMAppService` daemon registration). This build does not link the
//!   macOS system bridge yet, so [`RealHostSystem`] honestly returns
//!   `Unavailable { BLOCKED... }` instead of running any privileged fallback.
//! * Tests inject a fake [`HostSystem`] with scripted command output, so the
//!   state machine, cleanup verification and failure reporting run without
//!   touching the real Mac's pf/launchd state.
//!
//! Sections:
//! 1. Preferences, state machine and user-facing copy.
//! 2. Service plan / plist generation (pure).
//! 3. Host abstraction (`HostSystem`), real (no-op/BLOCKED) and fake (tests).
//! 4. Probe, residue checks and idempotent install/upgrade/stop/uninstall.
//! 5. Unit tests.

use proxybot_engine::gateway::helper_service::{
    GatewayCleanupFacts, HELPER_PROTOCOL_VERSION, HELPER_WIRE_MAX_BYTES, HelperEnvelope,
    HelperIdentity, HelperOperation, HelperOutcome, HelperRequest, HelperSecret,
    HelperServiceStatus, HelperWireResponse,
};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Launchd/Mach service label of the app-managed desktop helper.
pub const HELPER_LABEL: &str = "com.proxybot.desktop.helper";
/// Plist file name inside the app bundle's `Contents/Library/LaunchDaemons`.
pub const HELPER_PLIST_NAME: &str = "com.proxybot.desktop.helper.plist";
/// Bundle-relative plist path (SMAppService daemon registration uses this name).
pub const HELPER_PLIST_RELATIVE: &str =
    "Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist";
/// Bundle-relative helper executable path, referenced by `BundleProgram`.
pub const HELPER_PROGRAM_RELATIVE: &str = "Contents/Library/HelperTools/ProxyBotHelper";
/// Helper log path (diagnostics only; the helper must never log auth tokens).
pub const HELPER_LOG_PATH: &str = "/Library/Logs/ProxyBot/helper.log";
/// Legacy gateway LaunchDaemon label managed by the CLI/sidecar (checked for
/// residue on uninstall; not created by this module).
pub const LEGACY_GATEWAY_LABEL: &str = "com.proxybot.gateway";
/// Legacy gateway plist path.
pub const LEGACY_GATEWAY_PLIST: &str = "/Library/LaunchDaemons/com.proxybot.gateway.plist";
/// Gateway supervisor state directory/file written by the engine.
pub const GATEWAY_STATE_DIR: &str = "/tmp/proxybot-gateway";
pub const GATEWAY_STATE_FILE: &str = "/tmp/proxybot-gateway/state.json";
/// Fixed Unix-domain IPC socket exposed by the app-managed helper. The helper
/// creates the parent directory root-owned and the socket as 0666; every
/// request is still authenticated with the per-user pairing secret.
pub const HELPER_SOCKET_PATH: &str = "/Library/Application Support/ProxyBot/helper.sock";
/// Pairing-secret file inside the desktop profile directory. Created by the
/// app with mode 0600 before registering the helper; the root helper reads it
/// for the connecting peer's uid and verifies the HMAC on every request.
pub const HELPER_KEY_FILE: &str = "helper.key";
/// Maximum IPC response accepted from the helper.
pub const HELPER_IPC_MAX_RESPONSE: usize = HELPER_WIRE_MAX_BYTES;
/// Read/write timeout for one helper IPC request.
pub const HELPER_IPC_TIMEOUT_MS: u64 = 10_000;
/// Fixed transparent-gateway listener checked by helper cleanup verification.
pub const HELPER_TRANSPARENT_PORT: u16 = 8089;
/// pf anchors used by ProxyBot's gateway (checked for residue).
pub const PF_ANCHORS: [&str; 4] = [
    "com.apple/proxybot",
    "com.apple/proxybot-nat",
    "com.apple/proxybot-rdr",
    "com.apple/proxybot-tun",
];
/// pf anchor file written by the CLI gateway.
pub const PF_ANCHOR_FILE: &str = "/etc/pf.anchors/com.proxybot";
/// Program allowlist for [`HostSystem::run_command`]. Commands are built only
/// from fixed internal arguments (never from user input, helper requests, or
/// tool output).
pub const ALLOWED_PROGRAMS: [&str; 7] = [
    "/bin/launchctl",
    "/sbin/pfctl",
    "/usr/sbin/sysctl",
    "/sbin/ifconfig",
    "/sbin/route",
    "/usr/sbin/scutil",
    "/usr/sbin/lsof",
];
/// Honest marker for the missing system-authorization bridge in this build.
pub const BLOCKED_SYSTEM_AUTHORIZATION: &str = "BLOCKED: SMAppService/Authorization Services bridge is not linked in this desktop build; system authorization cannot be requested non-interactively and no sudo/terminal fallback is used";
/// Honest marker for the missing helper IPC transport in this build.
pub const BLOCKED_HELPER_IPC: &str =
    "BLOCKED: privileged helper IPC transport is not implemented in this build";

// ---------------------------------------------------------------------------
// Preferences
// ---------------------------------------------------------------------------

/// What happens to the background/gateway service when the app exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitBehavior {
    /// Default: stop the gateway and restore network settings on exit.
    StopOnExit,
    /// Explicit opt-in: keep the background service running after exit.
    ContinueInBackground,
}

impl QuitBehavior {
    pub fn user_label(self) -> &'static str {
        match self {
            Self::StopOnExit => "退出时停止并恢复",
            Self::ContinueInBackground => "退出后继续在后台运行",
        }
    }
}

impl Default for QuitBehavior {
    fn default() -> Self {
        Self::StopOnExit
    }
}

/// Uninstall data policy. Default is to keep the user's data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataRetentionPolicy {
    KeepData,
    DeleteData,
}

impl DataRetentionPolicy {
    pub fn user_label(self) -> &'static str {
        match self {
            Self::KeepData => "保留配置、证书和历史记录",
            Self::DeleteData => "删除配置、证书和历史记录",
        }
    }
}

impl Default for DataRetentionPolicy {
    fn default() -> Self {
        Self::KeepData
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostServicePreferences {
    pub quit_behavior: QuitBehavior,
    pub data_retention: DataRetentionPolicy,
}

impl Default for HostServicePreferences {
    fn default() -> Self {
        Self {
            quit_behavior: QuitBehavior::StopOnExit,
            data_retention: DataRetentionPolicy::KeepData,
        }
    }
}

// ---------------------------------------------------------------------------
// State machine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostServiceState {
    NotInstalled,
    NeedsAuthorization,
    /// System authorization prompt/flow is in progress.
    Authorizing,
    /// Installed, reachable, version-compatible; gateway is not running.
    Installed,
    /// Gateway verified running.
    Running,
    /// Installed helper/runtime do not match the bundled versions.
    NeedsUpgrade,
    Upgrading,
    /// Something cannot be confirmed or cleanup residue remains.
    RepairNeeded,
    Recovering,
    Uninstalling,
    Uninstalled,
}

impl HostServiceState {
    /// Stable internal name for advanced diagnostics only (never main copy).
    pub fn internal_name(self) -> &'static str {
        match self {
            Self::NotInstalled => "NotInstalled",
            Self::NeedsAuthorization => "NeedsAuthorization",
            Self::Authorizing => "Authorizing",
            Self::Installed => "Installed",
            Self::Running => "Running",
            Self::NeedsUpgrade => "NeedsUpgrade",
            Self::Upgrading => "Upgrading",
            Self::RepairNeeded => "RepairNeeded",
            Self::Recovering => "Recovering",
            Self::Uninstalling => "Uninstalling",
            Self::Uninstalled => "Uninstalled",
        }
    }
}

/// Unified product statuses from the Desktop user contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostUserStatus {
    NotReady,
    NeedsAuthorization,
    WaitingForDevice,
    Connected,
    Degraded,
    Recovering,
    Stopped,
}

impl HostUserStatus {
    pub fn user_label(self) -> &'static str {
        match self {
            Self::NotReady => "未准备",
            Self::NeedsAuthorization => "需要授权",
            Self::WaitingForDevice => "等待设备",
            Self::Connected => "已连接",
            Self::Degraded => "部分可用",
            Self::Recovering => "正在恢复",
            Self::Stopped => "已停止",
        }
    }
}

/// Verified facts from the probe. Used to derive [`HostServiceState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceFacts {
    pub platform_supported: bool,
    pub installed: bool,
    pub loaded: bool,
    pub helper_reachable: bool,
    pub gateway_running: bool,
    pub installed_protocol_version: Option<u32>,
    pub installed_helper_version: Option<String>,
    pub installed_runtime_version: Option<String>,
    pub bundled_helper_version: String,
    pub bundled_runtime_version: String,
    pub residual: ResidualReport,
}

impl ServiceFacts {
    /// Protocol + helper + runtime all match what the app expects. Any missing
    /// version (helper not reachable) is a mismatch, never "assume current".
    pub fn versions_match(&self) -> bool {
        self.installed_protocol_version == Some(HELPER_PROTOCOL_VERSION)
            && !self.bundled_helper_version.trim().is_empty()
            && self.installed_helper_version.as_deref()
                == Some(self.bundled_helper_version.as_str())
            && !self.bundled_runtime_version.trim().is_empty()
            && self.installed_runtime_version.as_deref()
                == Some(self.bundled_runtime_version.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    Observed(ServiceFacts),
    /// The probe could not establish facts (command failure, permission,
    /// malformed state, unknown authorization...). Never treat as success.
    Unknown {
        detail: String,
    },
}

/// Verified facts plus the SMAppService registration state. The registration
/// distinguishes "not installed" from "registered but waiting for the user's
/// approval" even though the daemon is not loaded yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostServiceProbeReport {
    pub facts: ServiceFacts,
    pub registration: ServiceRegistration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailedProbeOutcome {
    Observed(HostServiceProbeReport),
    Unknown { detail: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkChange {
    WifiWiredSwitch,
    LanIpChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostServiceEvent {
    /// Authoritative probe result.
    Probe(ServiceFacts),
    /// Authoritative probe result with SMAppService registration detail.
    ProbeWithRegistration {
        facts: ServiceFacts,
        registration: ServiceRegistration,
    },
    /// Probe could not establish facts.
    ProbeFailed {
        detail: String,
    },
    AuthorizationRequested,
    AuthorizationCompleted {
        granted: bool,
    },
    StartRequested,
    GatewayStartedVerified,
    StopRequested,
    StopCompleted {
        residual: ResidualReport,
    },
    AppExiting,
    SystemSleeping,
    SystemWake,
    NetworkChanged(NetworkChange),
    PortOccupied {
        port: u16,
    },
    HelperCrashed,
    UncleanShutdownDetected,
    UpgradeDetected,
    UpgradeRequested,
    UpgradeCompleted(ServiceFacts),
    RepairRequested,
    UninstallRequested,
    UninstallCompleted {
        residual: ResidualReport,
    },
    RecoveryCompleted {
        gateway_running: bool,
        residual: ResidualReport,
    },
}

/// Backend/UI action requested by a transition. Labels are deliberately not
/// part of this enum (see [`HostUiAction`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostServiceAction {
    None,
    RequestSystemAuthorization,
    VerifyInstallation,
    StartGateway,
    StopGatewayAndCleanup,
    ReconcileNetwork,
    RestartHelperAndReconcile,
    ReconcileAfterCrash,
    RepairService,
    UpgradeService,
    UninstallService { data_policy: DataRetentionPolicy },
    OpenSettings,
    SwitchToHttpProxy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostUiAction {
    None,
    Start,
    Authorize,
    StopAndRestore,
    Repair,
    Upgrade,
    Retry,
    OpenSettings,
    SwitchToHttpProxy,
    TestConnection,
    ShowDetails,
}

impl HostUiAction {
    pub fn user_label(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Start => "开始",
            Self::Authorize => "授权后台服务",
            Self::StopAndRestore => "停止并恢复",
            Self::Repair => "修复后台服务",
            Self::Upgrade => "更新后台服务",
            Self::Retry => "重试",
            Self::OpenSettings => "打开设置",
            Self::SwitchToHttpProxy => "改用 HTTP 代理",
            Self::TestConnection => "测试连接",
            Self::ShowDetails => "查看原因",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostServiceButton {
    pub action: HostUiAction,
    pub label: &'static str,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostServiceView {
    pub state: HostServiceState,
    pub status: HostUserStatus,
    pub status_label: &'static str,
    /// Main user-facing message (no internal terms).
    pub message: String,
    pub primary: Option<HostServiceButton>,
    pub secondary: Option<HostServiceButton>,
    /// Transient outcome from the last verified transition (e.g. "已修复").
    pub notice: Option<&'static str>,
    /// Raw technical detail for the advanced diagnostics page only. Main UI
    /// must not render this in place of `message`.
    pub technical_detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostServiceTransition {
    pub from: HostServiceState,
    pub to: HostServiceState,
    pub action: HostServiceAction,
    pub changed: bool,
    pub view: HostServiceView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HostServiceIssue {
    None,
    PreparingService,
    RepairingService,
    Residual(ResidualReport),
    PortOccupied(u16),
    ProbeUncertain(String),
    UnsupportedPlatform,
}

/// Pure state machine. Feed it verified events/probe facts; it never assumes a
/// success that was not verified.
#[derive(Debug, Clone)]
pub struct HostServiceController {
    state: HostServiceState,
    prefs: HostServicePreferences,
    issue: HostServiceIssue,
    notice: Option<&'static str>,
}

impl Default for HostServiceController {
    fn default() -> Self {
        Self::new()
    }
}

impl HostServiceController {
    pub fn new() -> Self {
        Self::with_preferences(HostServicePreferences::default())
    }

    pub fn with_preferences(prefs: HostServicePreferences) -> Self {
        Self {
            state: HostServiceState::NotInstalled,
            prefs,
            issue: HostServiceIssue::None,
            notice: None,
        }
    }

    pub fn state(&self) -> HostServiceState {
        self.state
    }

    pub fn preferences(&self) -> HostServicePreferences {
        self.prefs
    }

    pub fn set_preferences(&mut self, prefs: HostServicePreferences) {
        self.prefs = prefs;
    }

    /// Convenience: convert a probe outcome into the matching event, keeping
    /// "unknown" as a repair state rather than a success.
    pub fn apply_probe(&mut self, outcome: ProbeOutcome) -> HostServiceTransition {
        match outcome {
            ProbeOutcome::Observed(facts) => self.apply(HostServiceEvent::Probe(facts)),
            ProbeOutcome::Unknown { detail } => {
                self.apply(HostServiceEvent::ProbeFailed { detail })
            }
        }
    }

    /// Apply a detailed probe including SMAppService registration state.
    pub fn apply_detailed_probe(&mut self, outcome: DetailedProbeOutcome) -> HostServiceTransition {
        match outcome {
            DetailedProbeOutcome::Observed(report) => {
                self.apply(HostServiceEvent::ProbeWithRegistration {
                    facts: report.facts,
                    registration: report.registration,
                })
            }
            DetailedProbeOutcome::Unknown { detail } => {
                self.apply(HostServiceEvent::ProbeFailed { detail })
            }
        }
    }

    pub fn apply(&mut self, event: HostServiceEvent) -> HostServiceTransition {
        let from = self.state;
        let mut to = from;
        let mut action = HostServiceAction::None;
        let mut notice: Option<&'static str> = None;
        let mut issue: Option<HostServiceIssue> = None;

        match event {
            HostServiceEvent::Probe(facts) => {
                to = reconcile_facts(&facts);
                issue = Some(issue_for_facts(&facts, to));
                if matches!(from, HostServiceState::RepairNeeded)
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("已修复");
                } else if from == HostServiceState::Recovering
                    && matches!(self.issue, HostServiceIssue::RepairingService)
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("已修复");
                } else if from == HostServiceState::Recovering
                    && matches!(self.issue, HostServiceIssue::PreparingService)
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("后台服务已准备好");
                } else if from == HostServiceState::Upgrading
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("后台服务已更新");
                } else if from == HostServiceState::Authorizing
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("后台服务已准备好");
                }
            }
            HostServiceEvent::ProbeWithRegistration {
                facts,
                registration,
            } => {
                to = reconcile_facts_with_registration(&facts, &registration);
                issue = Some(issue_for_facts_with_registration(&facts, to, &registration));
                if matches!(from, HostServiceState::RepairNeeded)
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("已修复");
                } else if from == HostServiceState::Recovering
                    && matches!(self.issue, HostServiceIssue::RepairingService)
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("已修复");
                } else if from == HostServiceState::Recovering
                    && matches!(self.issue, HostServiceIssue::PreparingService)
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("后台服务已准备好");
                } else if from == HostServiceState::Upgrading
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("后台服务已更新");
                } else if from == HostServiceState::Authorizing
                    && matches!(to, HostServiceState::Installed | HostServiceState::Running)
                {
                    notice = Some("后台服务已准备好");
                }
            }
            HostServiceEvent::ProbeFailed { detail } => {
                to = HostServiceState::RepairNeeded;
                issue = Some(HostServiceIssue::ProbeUncertain(detail));
            }
            HostServiceEvent::AuthorizationRequested => {
                if !matches!(self.issue, HostServiceIssue::UnsupportedPlatform)
                    && matches!(
                        from,
                        HostServiceState::NotInstalled
                            | HostServiceState::NeedsAuthorization
                            | HostServiceState::Uninstalled
                            | HostServiceState::RepairNeeded
                    )
                {
                    to = HostServiceState::Authorizing;
                    action = HostServiceAction::RequestSystemAuthorization;
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::AuthorizationCompleted { granted } => {
                if from == HostServiceState::Authorizing {
                    if granted {
                        to = HostServiceState::Recovering;
                        action = HostServiceAction::VerifyInstallation;
                        issue = Some(HostServiceIssue::PreparingService);
                        notice = Some("正在准备后台服务");
                    } else {
                        to = HostServiceState::NeedsAuthorization;
                        issue = Some(HostServiceIssue::None);
                    }
                }
            }
            HostServiceEvent::StartRequested => match from {
                HostServiceState::Installed => {
                    to = HostServiceState::Recovering;
                    action = HostServiceAction::StartGateway;
                    issue = Some(HostServiceIssue::None);
                }
                HostServiceState::NotInstalled
                | HostServiceState::NeedsAuthorization
                | HostServiceState::Uninstalled
                    if !matches!(self.issue, HostServiceIssue::UnsupportedPlatform) =>
                {
                    to = HostServiceState::NeedsAuthorization;
                    action = HostServiceAction::None;
                    issue = Some(HostServiceIssue::None);
                }
                _ => {}
            },
            HostServiceEvent::GatewayStartedVerified => {
                if matches!(
                    from,
                    HostServiceState::Recovering
                        | HostServiceState::Installed
                        | HostServiceState::Running
                ) {
                    to = HostServiceState::Running;
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::StopRequested => {
                if from == HostServiceState::Running {
                    to = HostServiceState::Recovering;
                    action = HostServiceAction::StopGatewayAndCleanup;
                    issue = Some(HostServiceIssue::None);
                } else if from == HostServiceState::Installed {
                    to = HostServiceState::Installed;
                }
            }
            HostServiceEvent::StopCompleted { residual } => {
                if matches!(
                    from,
                    HostServiceState::Recovering | HostServiceState::Running
                ) {
                    if residual.is_clean() {
                        to = HostServiceState::Installed;
                        issue = Some(HostServiceIssue::None);
                        notice = Some("已停止并恢复网络设置");
                    } else {
                        to = HostServiceState::RepairNeeded;
                        issue = Some(HostServiceIssue::Residual(residual));
                    }
                }
            }
            HostServiceEvent::AppExiting => {
                if self.prefs.quit_behavior == QuitBehavior::StopOnExit
                    && from == HostServiceState::Running
                {
                    to = HostServiceState::Recovering;
                    action = HostServiceAction::StopGatewayAndCleanup;
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::SystemSleeping => {
                // The OS suspends the service; wake triggers reconciliation.
            }
            HostServiceEvent::SystemWake => {
                if matches!(
                    from,
                    HostServiceState::Running | HostServiceState::Recovering
                ) {
                    to = HostServiceState::Recovering;
                    action = HostServiceAction::ReconcileNetwork;
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::NetworkChanged(_) => {
                if matches!(
                    from,
                    HostServiceState::Running | HostServiceState::Recovering
                ) {
                    to = HostServiceState::Recovering;
                    action = HostServiceAction::ReconcileNetwork;
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::PortOccupied { port } => {
                if matches!(
                    from,
                    HostServiceState::Running
                        | HostServiceState::Recovering
                        | HostServiceState::Installed
                ) {
                    to = HostServiceState::RepairNeeded;
                    issue = Some(HostServiceIssue::PortOccupied(port));
                }
            }
            HostServiceEvent::HelperCrashed => {
                if from == HostServiceState::Running {
                    to = HostServiceState::Recovering;
                    action = HostServiceAction::RestartHelperAndReconcile;
                    issue = Some(HostServiceIssue::None);
                } else if from == HostServiceState::Installed {
                    to = HostServiceState::RepairNeeded;
                    issue = Some(HostServiceIssue::ProbeUncertain(
                        "helper process exited while installed".into(),
                    ));
                }
            }
            HostServiceEvent::UncleanShutdownDetected => {
                if matches!(
                    from,
                    HostServiceState::Running
                        | HostServiceState::Installed
                        | HostServiceState::NeedsUpgrade
                        | HostServiceState::RepairNeeded
                        | HostServiceState::Recovering
                ) {
                    to = HostServiceState::Recovering;
                    action = HostServiceAction::ReconcileAfterCrash;
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::UpgradeDetected => {
                if matches!(
                    from,
                    HostServiceState::Installed
                        | HostServiceState::Running
                        | HostServiceState::RepairNeeded
                ) {
                    to = HostServiceState::NeedsUpgrade;
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::UpgradeRequested => {
                if from == HostServiceState::NeedsUpgrade {
                    to = HostServiceState::Upgrading;
                    action = HostServiceAction::UpgradeService;
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::UpgradeCompleted(facts) => {
                if from == HostServiceState::Upgrading {
                    to = reconcile_facts(&facts);
                    issue = Some(issue_for_facts(&facts, to));
                    if matches!(to, HostServiceState::Installed | HostServiceState::Running) {
                        notice = Some("后台服务已更新");
                    }
                }
            }
            HostServiceEvent::RepairRequested => match from {
                HostServiceState::RepairNeeded => {
                    to = HostServiceState::Recovering;
                    action = HostServiceAction::RepairService;
                    issue = Some(HostServiceIssue::RepairingService);
                }
                HostServiceState::NeedsUpgrade => {
                    to = HostServiceState::Upgrading;
                    action = HostServiceAction::UpgradeService;
                    issue = Some(HostServiceIssue::None);
                }
                _ => {}
            },
            HostServiceEvent::UninstallRequested => {
                if !matches!(
                    from,
                    HostServiceState::Uninstalling | HostServiceState::Uninstalled
                ) {
                    to = HostServiceState::Uninstalling;
                    action = HostServiceAction::UninstallService {
                        data_policy: self.prefs.data_retention,
                    };
                    issue = Some(HostServiceIssue::None);
                }
            }
            HostServiceEvent::UninstallCompleted { residual } => {
                if from == HostServiceState::Uninstalling {
                    if residual.is_clean() {
                        to = HostServiceState::Uninstalled;
                        issue = Some(HostServiceIssue::None);
                        notice = Some("后台服务已移除");
                    } else {
                        to = HostServiceState::RepairNeeded;
                        issue = Some(HostServiceIssue::Residual(residual));
                    }
                }
            }
            HostServiceEvent::RecoveryCompleted {
                gateway_running,
                residual,
            } => {
                if from == HostServiceState::Recovering {
                    if residual.is_clean() {
                        to = if gateway_running {
                            HostServiceState::Running
                        } else {
                            HostServiceState::Installed
                        };
                        issue = Some(HostServiceIssue::None);
                    } else {
                        to = HostServiceState::RepairNeeded;
                        issue = Some(HostServiceIssue::Residual(residual));
                    }
                }
            }
        }

        if let Some(issue) = issue {
            self.issue = issue;
        }
        self.state = to;
        self.notice = notice;
        HostServiceTransition {
            from,
            to,
            action,
            changed: from != to,
            view: self.view(),
        }
    }

    fn technical_detail(&self) -> Option<String> {
        match &self.issue {
            HostServiceIssue::Residual(report) => Some(report.technical_summary()),
            HostServiceIssue::ProbeUncertain(detail) => Some(detail.clone()),
            HostServiceIssue::UnsupportedPlatform => Some("platform_supported=false".into()),
            HostServiceIssue::PortOccupied(port) => Some(format!("port_occupied={port}")),
            HostServiceIssue::None
            | HostServiceIssue::PreparingService
            | HostServiceIssue::RepairingService => None,
        }
    }

    pub fn view(&self) -> HostServiceView {
        let state = self.state;
        let status = user_status(state);
        let mut view = HostServiceView {
            state,
            status,
            status_label: status.user_label(),
            message: String::new(),
            primary: None,
            secondary: None,
            notice: self.notice,
            technical_detail: self.technical_detail(),
        };
        match state {
            HostServiceState::NotInstalled => {
                if matches!(self.issue, HostServiceIssue::UnsupportedPlatform) {
                    view.message = "当前系统不支持局域网透明网关，请改用 HTTP 代理。".into();
                    view.secondary = Some(button(HostUiAction::SwitchToHttpProxy, true));
                } else {
                    view.message = "尚未开始。".into();
                    view.primary = Some(button(HostUiAction::Start, true));
                }
            }
            HostServiceState::NeedsAuthorization => {
                view.message = "需要授权后台服务，才能接入不读取代理的设备。".into();
                view.primary = Some(button(HostUiAction::Authorize, true));
                view.secondary = Some(button(HostUiAction::SwitchToHttpProxy, true));
            }
            HostServiceState::Authorizing => {
                view.message = "请在系统授权提示中允许 ProxyBot 准备后台服务。".into();
                view.primary = Some(disabled_button("等待授权…"));
            }
            HostServiceState::Installed => {
                view.message = "后台服务已准备好，当前没有运行。".into();
                view.primary = Some(button(HostUiAction::Start, true));
            }
            HostServiceState::Running => {
                view.message = "局域网透明网关正在运行。".into();
                view.primary = Some(button(HostUiAction::StopAndRestore, true));
                view.secondary = Some(button(HostUiAction::TestConnection, true));
            }
            HostServiceState::NeedsUpgrade => {
                view.message = "后台服务需要更新后才能继续使用。".into();
                view.primary = Some(button(HostUiAction::Upgrade, true));
                view.secondary = Some(button(HostUiAction::SwitchToHttpProxy, true));
            }
            HostServiceState::Upgrading => {
                view.message = "正在更新后台服务…".into();
                view.primary = Some(disabled_button("正在更新…"));
            }
            HostServiceState::RepairNeeded => {
                let (message, primary_action, primary_label) = match &self.issue {
                    HostServiceIssue::Residual(_) => (
                        "自动恢复失败，部分网络设置可能还保留着。".to_string(),
                        HostUiAction::Repair,
                        "修复后台服务",
                    ),
                    HostServiceIssue::PortOccupied(port) => (
                        format!("端口 {port} 被占用，请在设置中换一个端口。"),
                        HostUiAction::OpenSettings,
                        "打开设置",
                    ),
                    HostServiceIssue::UnsupportedPlatform => (
                        "当前系统不支持局域网透明网关，请改用 HTTP 代理。".to_string(),
                        HostUiAction::SwitchToHttpProxy,
                        "改用 HTTP 代理",
                    ),
                    HostServiceIssue::ProbeUncertain(_) | HostServiceIssue::None => (
                        "无法确认后台服务状态，需要检查。".to_string(),
                        HostUiAction::Repair,
                        "修复后台服务",
                    ),
                    HostServiceIssue::PreparingService | HostServiceIssue::RepairingService => (
                        "后台服务需要修复。".to_string(),
                        HostUiAction::Repair,
                        "修复后台服务",
                    ),
                };
                view.message = message;
                view.primary = Some(HostServiceButton {
                    action: primary_action,
                    label: primary_label,
                    enabled: true,
                });
                view.secondary = Some(button(HostUiAction::ShowDetails, true));
            }
            HostServiceState::Recovering => {
                view.message = if matches!(self.issue, HostServiceIssue::PreparingService) {
                    "正在准备后台服务…".into()
                } else if matches!(self.issue, HostServiceIssue::RepairingService) {
                    "正在修复后台服务…".into()
                } else {
                    "正在恢复连接…".into()
                };
                view.primary = Some(disabled_button("正在恢复…"));
            }
            HostServiceState::Uninstalling => {
                view.message = "正在卸载后台服务并清理网络设置…".into();
                view.primary = Some(disabled_button("正在恢复…"));
            }
            HostServiceState::Uninstalled => {
                view.message = "后台服务已移除，网络设置已恢复。".into();
                view.primary = Some(HostServiceButton {
                    action: HostUiAction::Start,
                    label: "重新开始",
                    enabled: true,
                });
            }
        }
        view
    }
}

fn user_status(state: HostServiceState) -> HostUserStatus {
    match state {
        HostServiceState::NotInstalled => HostUserStatus::NotReady,
        HostServiceState::Uninstalled => HostUserStatus::Stopped,
        HostServiceState::NeedsAuthorization | HostServiceState::Authorizing => {
            HostUserStatus::NeedsAuthorization
        }
        HostServiceState::Installed => HostUserStatus::Stopped,
        HostServiceState::Running => HostUserStatus::Connected,
        HostServiceState::NeedsUpgrade | HostServiceState::RepairNeeded => HostUserStatus::Degraded,
        HostServiceState::Upgrading
        | HostServiceState::Recovering
        | HostServiceState::Uninstalling => HostUserStatus::Recovering,
    }
}

fn button(action: HostUiAction, enabled: bool) -> HostServiceButton {
    HostServiceButton {
        action,
        label: action.user_label(),
        enabled,
    }
}

fn disabled_button(label: &'static str) -> HostServiceButton {
    HostServiceButton {
        action: HostUiAction::None,
        label,
        enabled: false,
    }
}

/// Derive the state from facts only. Unknown/incomplete facts produce
/// `RepairNeeded`, never `Installed`/`Running`.
pub fn reconcile_facts(facts: &ServiceFacts) -> HostServiceState {
    if !facts.platform_supported {
        return HostServiceState::NotInstalled;
    }
    if !facts.installed {
        if facts.gateway_running || !facts.residual.is_clean() {
            return HostServiceState::RepairNeeded;
        }
        return HostServiceState::NotInstalled;
    }
    if !facts.residual.is_clean() {
        return HostServiceState::RepairNeeded;
    }
    if !facts.helper_reachable {
        return HostServiceState::RepairNeeded;
    }
    if facts.bundled_helper_version.trim().is_empty()
        || facts.bundled_runtime_version.trim().is_empty()
    {
        return HostServiceState::RepairNeeded;
    }
    if !facts.versions_match() {
        return HostServiceState::NeedsUpgrade;
    }
    if facts.gateway_running {
        HostServiceState::Running
    } else {
        HostServiceState::Installed
    }
}

fn issue_for_facts(facts: &ServiceFacts, state: HostServiceState) -> HostServiceIssue {
    if !facts.platform_supported {
        return HostServiceIssue::UnsupportedPlatform;
    }
    if state == HostServiceState::RepairNeeded {
        if !facts.residual.is_clean() {
            return HostServiceIssue::Residual(facts.residual.clone());
        }
        if facts.installed && !facts.helper_reachable {
            return HostServiceIssue::ProbeUncertain(
                "background service is loaded but the helper did not respond".into(),
            );
        }
        if facts.installed && (!facts.versions_match()) {
            return HostServiceIssue::None;
        }
    }
    HostServiceIssue::None
}

/// Reconcile facts together with the verified SMAppService registration state.
///
/// A registered daemon awaiting approval is `NeedsAuthorization` even though
/// launchd has not loaded it yet. An unknown registration is `RepairNeeded`,
/// and a loaded launchd job that is not registered through the app's
/// SMAppService domain is a conflict (also `RepairNeeded`) rather than success.
pub fn reconcile_facts_with_registration(
    facts: &ServiceFacts,
    registration: &ServiceRegistration,
) -> HostServiceState {
    if !facts.platform_supported {
        return HostServiceState::NotInstalled;
    }
    match registration {
        ServiceRegistration::RequiresApproval => HostServiceState::NeedsAuthorization,
        ServiceRegistration::Unknown(_) => HostServiceState::RepairNeeded,
        ServiceRegistration::Enabled => {
            let mut facts = facts.clone();
            facts.installed = true;
            reconcile_facts(&facts)
        }
        ServiceRegistration::NotRegistered | ServiceRegistration::NotFound => {
            if facts.loaded || facts.gateway_running {
                HostServiceState::RepairNeeded
            } else {
                let mut facts = facts.clone();
                facts.installed = false;
                reconcile_facts(&facts)
            }
        }
    }
}

fn issue_for_facts_with_registration(
    facts: &ServiceFacts,
    state: HostServiceState,
    registration: &ServiceRegistration,
) -> HostServiceIssue {
    match registration {
        ServiceRegistration::RequiresApproval => HostServiceIssue::None,
        ServiceRegistration::Unknown(detail) => HostServiceIssue::ProbeUncertain(format!(
            "SMAppService registration is unknown: {detail}"
        )),
        _ => {
            if state == HostServiceState::RepairNeeded
                && matches!(
                    registration,
                    ServiceRegistration::NotRegistered | ServiceRegistration::NotFound
                )
                && (facts.loaded || facts.gateway_running)
            {
                HostServiceIssue::ProbeUncertain(
                    "service is loaded but not registered through the app".into(),
                )
            } else {
                issue_for_facts(facts, state)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Service plan / plist generation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperPaths {
    /// App bundle `Contents` directory.
    pub bundle_root: PathBuf,
    /// `Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist`
    pub plist_path: PathBuf,
    /// `Contents/Library/HelperTools/ProxyBotHelper`
    pub helper_program: PathBuf,
}

impl HelperPaths {
    pub fn for_app_bundle(app_bundle: impl AsRef<Path>) -> Self {
        let bundle_root = app_bundle.as_ref().join("Contents");
        Self {
            plist_path: bundle_root
                .join("Library")
                .join("LaunchDaemons")
                .join(HELPER_PLIST_NAME),
            helper_program: bundle_root
                .join("Library")
                .join("HelperTools")
                .join("ProxyBotHelper"),
            bundle_root,
        }
    }
}

/// Bundled component versions the app expects the helper to match (MIN-96
/// runtime manifest values, passed in by the caller).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundledVersions {
    pub helper_version: String,
    pub runtime_version: String,
}

impl BundledVersions {
    pub fn new(helper_version: impl Into<String>, runtime_version: impl Into<String>) -> Self {
        Self {
            helper_version: helper_version.into(),
            runtime_version: runtime_version.into(),
        }
    }
}

/// Compile-time helper/runtime versions. CI packaging may pass
/// `PROXYBOT_HELPER_VERSION` / `PROXYBOT_RUNTIME_VERSION` to both the app and
/// helper builds so the authenticated protocol stays aligned; local debug
/// builds default to the package version. These are fixed build inputs, not
/// environment variables read at runtime.
pub fn default_bundled_versions() -> BundledVersions {
    let helper = option_env!("PROXYBOT_HELPER_VERSION")
        .unwrap_or(env!("CARGO_PKG_VERSION"))
        .to_string();
    let runtime = option_env!("PROXYBOT_RUNTIME_VERSION")
        .unwrap_or(env!("CARGO_PKG_VERSION"))
        .to_string();
    BundledVersions::new(helper, runtime)
}

/// Helper identity used by the privileged helper executable.
pub fn build_helper_identity() -> HelperIdentity {
    let bundled = default_bundled_versions();
    HelperIdentity::new(bundled.helper_version, bundled.runtime_version)
}

/// Controlled macOS system authorization request: SMAppService daemon
/// registration/unregistration, always interactive (system prompt), never a
/// terminal/sudo fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAuthorizationAction {
    RegisterDaemon,
    UpgradeDaemon,
    UnregisterDaemon,
}

impl SystemAuthorizationAction {
    pub fn internal_name(self) -> &'static str {
        match self {
            Self::RegisterDaemon => "register_daemon",
            Self::UpgradeDaemon => "upgrade_daemon",
            Self::UnregisterDaemon => "unregister_daemon",
        }
    }

    pub fn system_api(self) -> &'static str {
        "SMAppService"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemAuthorizationRequest {
    pub action: SystemAuthorizationAction,
    pub plist_name: &'static str,
    pub system_api: &'static str,
    /// Must be surfaced by the app as a system authorization prompt.
    pub interactive: bool,
}

pub fn system_authorization_request(
    action: SystemAuthorizationAction,
) -> SystemAuthorizationRequest {
    SystemAuthorizationRequest {
        action,
        plist_name: HELPER_PLIST_NAME,
        system_api: action.system_api(),
        interactive: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStep {
    VerifyBundledHelper,
    StopExistingGateway,
    RegisterHelperService,
    UpgradeHelperService,
    VerifyInstalledVersion,
    StopGatewayAndVerifyCleanup,
    UnregisterHelperService,
    VerifyServiceRemoved,
    ApplyDataPolicy,
}

impl ServiceStep {
    pub fn internal_name(self) -> &'static str {
        match self {
            Self::VerifyBundledHelper => "verify_bundled_helper",
            Self::StopExistingGateway => "stop_existing_gateway",
            Self::RegisterHelperService => "register_helper_service",
            Self::UpgradeHelperService => "upgrade_helper_service",
            Self::VerifyInstalledVersion => "verify_installed_version",
            Self::StopGatewayAndVerifyCleanup => "stop_gateway_and_verify_cleanup",
            Self::UnregisterHelperService => "unregister_helper_service",
            Self::VerifyServiceRemoved => "verify_service_removed",
            Self::ApplyDataPolicy => "apply_data_policy",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperServicePlan {
    pub label: &'static str,
    pub plist_name: &'static str,
    pub plist_xml: String,
    pub helper_program: PathBuf,
    pub bundled: BundledVersions,
    pub steps: Vec<ServiceStep>,
    pub authorization_request: SystemAuthorizationRequest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperUninstallPlan {
    pub label: &'static str,
    pub steps: Vec<ServiceStep>,
    pub authorization_request: SystemAuthorizationRequest,
    pub data_policy: DataRetentionPolicy,
}

pub fn plan_helper_install(paths: &HelperPaths, bundled: &BundledVersions) -> HelperServicePlan {
    HelperServicePlan {
        label: HELPER_LABEL,
        plist_name: HELPER_PLIST_NAME,
        plist_xml: render_helper_plist(),
        helper_program: paths.helper_program.clone(),
        bundled: bundled.clone(),
        steps: vec![
            ServiceStep::VerifyBundledHelper,
            ServiceStep::StopExistingGateway,
            ServiceStep::RegisterHelperService,
            ServiceStep::VerifyInstalledVersion,
        ],
        authorization_request: system_authorization_request(
            SystemAuthorizationAction::RegisterDaemon,
        ),
    }
}

pub fn plan_helper_upgrade(paths: &HelperPaths, bundled: &BundledVersions) -> HelperServicePlan {
    HelperServicePlan {
        label: HELPER_LABEL,
        plist_name: HELPER_PLIST_NAME,
        plist_xml: render_helper_plist(),
        helper_program: paths.helper_program.clone(),
        bundled: bundled.clone(),
        steps: vec![
            ServiceStep::VerifyBundledHelper,
            ServiceStep::StopExistingGateway,
            ServiceStep::UpgradeHelperService,
            ServiceStep::VerifyInstalledVersion,
        ],
        authorization_request: system_authorization_request(
            SystemAuthorizationAction::UpgradeDaemon,
        ),
    }
}

pub fn plan_helper_uninstall(data_policy: DataRetentionPolicy) -> HelperUninstallPlan {
    HelperUninstallPlan {
        label: HELPER_LABEL,
        steps: vec![
            ServiceStep::StopGatewayAndVerifyCleanup,
            ServiceStep::UnregisterHelperService,
            ServiceStep::VerifyServiceRemoved,
            ServiceStep::ApplyDataPolicy,
        ],
        authorization_request: system_authorization_request(
            SystemAuthorizationAction::UnregisterDaemon,
        ),
        data_policy,
    }
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Render the helper LaunchDaemon plist embedded in the app bundle. Only fixed
/// constants are interpolated; there are no user-controlled arguments.
pub fn render_helper_plist() -> String {
    let label = xml_escape(HELPER_LABEL);
    let program = xml_escape(HELPER_PROGRAM_RELATIVE);
    let log = xml_escape(HELPER_LOG_PATH);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>BundleProgram</key>
    <string>{program}</string>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
    <key>ThrottleInterval</key>
    <integer>5</integer>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
</dict>
</plist>
"#
    )
}

// ---------------------------------------------------------------------------
// Pairing secret and authenticated IPC client
// ---------------------------------------------------------------------------

/// Per-profile pairing secret file. Only the desktop user can read it (mode
/// 0600); the root helper resolves the same file from the connecting peer's
/// uid and never exposes the key through IPC or logs.
pub fn helper_key_path(data_dir: &Path) -> PathBuf {
    data_dir.join(HELPER_KEY_FILE)
}

fn validate_pairing_secret(bytes: &[u8]) -> Result<HelperSecret, String> {
    HelperSecret::from_slice(bytes).map_err(|_| "helper pairing key is invalid".into())
}

#[cfg(all(unix, target_os = "macos"))]
const HELPER_KEY_O_NOFOLLOW: i32 = 0x0100;
#[cfg(all(unix, not(target_os = "macos")))]
const HELPER_KEY_O_NOFOLLOW: i32 = 0o400000;
#[cfg(all(unix, target_os = "macos"))]
const HELPER_KEY_O_CLOEXEC: i32 = 0x1000000;
#[cfg(all(unix, not(target_os = "macos")))]
const HELPER_KEY_O_CLOEXEC: i32 = 0o2000000;
#[cfg(all(unix, target_os = "macos"))]
const HELPER_KEY_O_NONBLOCK: i32 = 0x0004;
#[cfg(all(unix, not(target_os = "macos")))]
const HELPER_KEY_O_NONBLOCK: i32 = 0o4000;

/// Load the pairing secret without creating it. Missing/invalid is an error,
/// never a reason to generate a throwaway key that would not match the helper.
pub fn load_helper_secret(data_dir: &Path) -> Result<HelperSecret, String> {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let owner = unsafe { geteuid() };
        load_helper_secret_for_owner(data_dir, owner)
    }
    #[cfg(not(unix))]
    {
        let path = helper_key_path(data_dir);
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("helper pairing key is unavailable: {error}"))?;
        validate_pairing_secret(&bytes)
    }
}

/// Load the pairing secret for the account that must own it. On Unix the file
/// is opened with `O_NOFOLLOW` (plus `O_CLOEXEC`/`O_NONBLOCK`), then every
/// attribute and the content are taken from the same open descriptor so a
/// path replacement between validation and read cannot switch the key under
/// the caller. The file must be a regular file, owned by `expected_owner`,
/// mode exactly 0600, and exactly 32 bytes. Errors are fixed strings and never
/// contain key bytes.
pub fn load_helper_secret_for_owner(
    data_dir: &Path,
    expected_owner: u32,
) -> Result<HelperSecret, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut options = std::fs::OpenOptions::new();
        options
            .read(true)
            .custom_flags(HELPER_KEY_O_NOFOLLOW | HELPER_KEY_O_CLOEXEC | HELPER_KEY_O_NONBLOCK);
        let file = options
            .open(helper_key_path(data_dir))
            .map_err(|_| "helper pairing key is unavailable".to_string())?;
        read_helper_secret_from_open_file(file, expected_owner)
    }
    #[cfg(not(unix))]
    {
        let _ = expected_owner;
        let bytes = std::fs::read(helper_key_path(data_dir))
            .map_err(|error| format!("helper pairing key is unavailable: {error}"))?;
        validate_pairing_secret(&bytes)
    }
}

#[cfg(unix)]
fn read_helper_secret_from_open_file(
    mut file: std::fs::File,
    expected_owner: u32,
) -> Result<HelperSecret, String> {
    use std::io::Read as _;
    use std::os::unix::fs::MetadataExt as _;
    let metadata = file
        .metadata()
        .map_err(|_| "helper pairing key is unavailable".to_string())?;
    if !metadata.file_type().is_file() {
        return Err("helper pairing key is not a regular file".into());
    }
    if metadata.uid() != expected_owner {
        return Err("helper pairing key owner mismatch".into());
    }
    if metadata.mode() & 0o7777 != 0o600 {
        return Err("helper pairing key permissions are not 0600".into());
    }
    if metadata.len() != 32 {
        return Err("helper pairing key has an invalid length".into());
    }
    // Read one extra byte so growth after the metadata check is detected.
    let mut bytes = [0u8; 33];
    let mut filled = 0usize;
    while filled < bytes.len() {
        match file.read(&mut bytes[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(_) => {
                bytes.fill(0);
                return Err("helper pairing key is unavailable".into());
            }
        }
    }
    if filled != 32 {
        bytes.fill(0);
        return Err("helper pairing key has an invalid length".into());
    }
    let secret = validate_pairing_secret(&bytes[..32]);
    bytes.fill(0);
    secret
}

/// Create the pairing secret with mode 0600 if absent, otherwise load and
/// validate the existing one. Never overwrites an existing key (that would
/// silently unpair an installed helper).
pub fn load_or_create_helper_secret(data_dir: &Path) -> Result<HelperSecret, String> {
    std::fs::create_dir_all(data_dir)
        .map_err(|error| format!("cannot create profile directory: {error}"))?;
    let path = helper_key_path(data_dir);
    if path.exists() {
        return load_helper_secret(data_dir);
    }
    let secret = HelperSecret::generate().map_err(|_| "helper OS random source unavailable")?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(mut file) => {
            use std::io::Write as _;
            // Write the raw 32 key bytes; HelperSecret never renders them.
            let bytes = secret.to_raw_bytes();
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|error| format!("cannot write helper pairing key: {error}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                    .map_err(|error| format!("cannot secure helper pairing key: {error}"))?;
            }
            Ok(secret)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            load_helper_secret(data_dir)
        }
        Err(error) => Err(format!("cannot create helper pairing key: {error}")),
    }
}

/// Resolve the pairing secret for a connecting peer uid on macOS. The helper
/// only reads the fixed profile path for that user; requests cannot supply a
/// path, home directory or key.
#[cfg(target_os = "macos")]
pub fn helper_data_dir_for_peer_uid(uid: u32) -> Result<PathBuf, String> {
    #[repr(C)]
    struct Passwd {
        pw_name: *mut std::ffi::c_char,
        pw_passwd: *mut std::ffi::c_char,
        pw_uid: u32,
        pw_gid: u32,
        pw_change: i64,
        pw_class: *mut std::ffi::c_char,
        pw_gecos: *mut std::ffi::c_char,
        pw_dir: *mut std::ffi::c_char,
        pw_shell: *mut std::ffi::c_char,
        pw_expire: i64,
        pw_fields: i32,
    }
    unsafe extern "C" {
        fn getpwuid(uid: u32) -> *mut Passwd;
    }
    let home = {
        let entry = unsafe { getpwuid(uid) };
        if entry.is_null() {
            return Err("cannot resolve helper peer account".into());
        }
        let dir = unsafe { (*entry).pw_dir };
        if dir.is_null() {
            return Err("helper peer account has no home directory".into());
        }
        let cstr = unsafe { std::ffi::CStr::from_ptr(dir) };
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(cstr.to_bytes()))
    };
    Ok(home
        .join("Library")
        .join("Application Support")
        .join("ProxyBot"))
}

#[cfg(target_os = "macos")]
pub fn helper_secret_for_peer_uid(uid: u32) -> Result<HelperSecret, String> {
    load_helper_secret_for_owner(&helper_data_dir_for_peer_uid(uid)?, uid)
}

/// Typed IPC failure: stable code (same codes as the protocol model), optional
/// helper identity snapshot for version mismatch diagnostics, and a technical
/// detail that never contains the pairing key or auth token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperIpcFailure {
    pub code: String,
    pub detail: String,
    pub status: Option<HelperServiceStatus>,
}

impl HelperIpcFailure {
    fn transport(detail: String) -> Self {
        Self {
            code: "helper_ipc_unavailable".into(),
            detail,
            status: None,
        }
    }

    fn protocol(detail: &str) -> Self {
        Self {
            code: "helper_ipc_protocol_error".into(),
            detail: detail.to_string(),
            status: None,
        }
    }

    pub fn is_version_mismatch(&self) -> bool {
        matches!(
            self.code.as_str(),
            "helper_version_mismatch"
                | "helper_runtime_version_mismatch"
                | "helper_protocol_mismatch"
        )
    }
}

/// Versions the desktop app expects the helper to match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperClientVersions {
    pub helper_version: String,
    pub runtime_version: String,
    pub app_version: String,
}

impl HelperClientVersions {
    pub fn new(
        helper_version: impl Into<String>,
        runtime_version: impl Into<String>,
        app_version: impl Into<String>,
    ) -> Self {
        Self {
            helper_version: helper_version.into(),
            runtime_version: runtime_version.into(),
            app_version: app_version.into(),
        }
    }

    pub fn bundled(bundled: &BundledVersions) -> Self {
        Self {
            helper_version: bundled.helper_version.clone(),
            runtime_version: bundled.runtime_version.clone(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}

fn helper_request_id(now_ms: i64) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "req-{}-{}-{}",
        std::process::id(),
        now_ms,
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Current Unix time in milliseconds for request issue times.
pub fn current_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Send one authenticated, version-bound request over the helper Unix socket
/// and verify the signed response. Transport/protocol failures map to
/// [`HelperIpcFailure`]; version mismatches keep the helper's own identity
/// snapshot so the probe can report "needs upgrade" instead of "unknown".
#[cfg(unix)]
pub fn helper_ipc_call_at(
    socket_path: &Path,
    secret: &HelperSecret,
    operation: HelperOperation,
    versions: &HelperClientVersions,
    now_ms: i64,
) -> Result<HelperOutcome, HelperIpcFailure> {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let request_id = helper_request_id(now_ms);
    let request = HelperRequest::new(
        operation,
        versions.helper_version.clone(),
        versions.runtime_version.clone(),
        versions.app_version.clone(),
        request_id.clone(),
        now_ms,
    );
    let envelope = HelperEnvelope::sign(secret, request)
        .map_err(|_| HelperIpcFailure::protocol("cannot sign helper request"))?;
    let mut payload = envelope
        .encode_json()
        .map_err(|_| HelperIpcFailure::protocol("cannot encode helper request"))?
        .into_bytes();
    payload.push(b'\n');

    let mut stream = UnixStream::connect(socket_path).map_err(|error| {
        HelperIpcFailure::transport(format!("helper IPC connect failed: {error}"))
    })?;
    let timeout = Duration::from_millis(HELPER_IPC_TIMEOUT_MS);
    stream.set_read_timeout(Some(timeout)).map_err(|error| {
        HelperIpcFailure::transport(format!("helper IPC timeout setup: {error}"))
    })?;
    stream.set_write_timeout(Some(timeout)).map_err(|error| {
        HelperIpcFailure::transport(format!("helper IPC timeout setup: {error}"))
    })?;
    stream.write_all(&payload).map_err(|error| {
        HelperIpcFailure::transport(format!("helper IPC write failed: {error}"))
    })?;
    let _ = stream.shutdown(std::net::Shutdown::Write);

    let mut response_bytes = Vec::new();
    stream
        .take((HELPER_IPC_MAX_RESPONSE + 1) as u64)
        .read_to_end(&mut response_bytes)
        .map_err(|error| HelperIpcFailure::transport(format!("helper IPC read failed: {error}")))?;
    if response_bytes.len() > HELPER_IPC_MAX_RESPONSE {
        return Err(HelperIpcFailure::protocol("helper response is too large"));
    }
    let text = std::str::from_utf8(&response_bytes)
        .map_err(|_| HelperIpcFailure::protocol("helper response is not UTF-8"))?
        .trim();
    if text.is_empty() {
        return Err(HelperIpcFailure::protocol("helper returned no response"));
    }
    let response = HelperWireResponse::decode_json(text)
        .map_err(|_| HelperIpcFailure::protocol("helper response is malformed"))?;
    response
        .verify(secret)
        .map_err(|_| HelperIpcFailure::protocol("helper response authentication failed"))?;
    if response.request_id.as_deref() != Some(request_id.as_str()) {
        return Err(HelperIpcFailure::protocol(
            "helper response is bound to a different request",
        ));
    }
    if let Some(error) = &response.error {
        return Err(HelperIpcFailure {
            code: error.code.clone(),
            detail: format!("helper reported {}", error.code),
            status: response.status.clone(),
        });
    }
    response
        .outcome(secret)
        .map_err(|_| HelperIpcFailure::protocol("helper response outcome is invalid"))
}

#[cfg(not(unix))]
pub fn helper_ipc_call_at(
    _socket_path: &Path,
    _secret: &HelperSecret,
    _operation: HelperOperation,
    _versions: &HelperClientVersions,
    _now_ms: i64,
) -> Result<HelperOutcome, HelperIpcFailure> {
    Err(HelperIpcFailure::transport(
        "helper IPC is only supported on macOS".into(),
    ))
}

// ---------------------------------------------------------------------------
// Host abstraction
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn combined(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }
}

/// Fixed internal command description. Never built from user or helper input;
/// the program is constrained by [`ALLOWED_PROGRAMS`] in the real host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub purpose: &'static str,
    pub program: &'static str,
    pub args: Vec<String>,
}

impl CommandSpec {
    fn new(
        purpose: &'static str,
        program: &'static str,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            purpose,
            program,
            args: args.into_iter().map(Into::into).collect(),
        }
    }
}

pub fn program_is_allowed(program: &str) -> bool {
    ALLOWED_PROGRAMS.contains(&program)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayStopReport {
    NotRunning,
    AlreadyStopped,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorizationOutcome {
    /// The system bridge reports the daemon operation completed/accepted. The
    /// caller must still probe and verify before showing success.
    Authorized,
    Denied,
    /// The system prompt must be shown to the user.
    UserInteractionRequired,
    /// The system bridge is unavailable in this build; detail starts with
    /// `BLOCKED:`.
    Unavailable {
        detail: String,
    },
    /// The system bridge exists but the operation failed; the detail is a
    /// technical code/stage and never a privilege escalation hint.
    Failed {
        detail: String,
    },
}

/// Narrow host boundary. All system effects are injected through this trait so
/// tests can script command output and never touch the real Mac.
pub trait HostSystem {
    fn is_macos(&self) -> bool;
    fn run_command(&self, spec: &CommandSpec) -> Result<CommandOutput, String>;
    fn read_text(&self, path: &Path) -> Result<Option<String>, String>;
    fn path_exists(&self, path: &Path) -> Result<bool, String>;
    fn helper_status(&self) -> Result<HelperServiceStatus, String>;
    /// Detailed helper probe used by the state machine. The default adapts the
    /// simple `helper_status` so existing fake hosts keep working; the real host
    /// preserves version-mismatch identity and transport error codes.
    fn helper_probe(&self) -> Result<HelperServiceStatus, HelperProbeError> {
        self.helper_status().map_err(|detail| HelperProbeError {
            code: "helper_ipc_unavailable".into(),
            detail,
            status: None,
        })
    }
    fn request_system_authorization(
        &self,
        action: SystemAuthorizationAction,
    ) -> AuthorizationOutcome;
    /// SMAppService registration state. Default `NotRegistered` for old fakes;
    /// `RealHostSystem` queries the actual ServiceManagement status on macOS.
    fn service_registration(&self) -> Result<ServiceRegistration, String> {
        Ok(ServiceRegistration::NotRegistered)
    }
    /// Create/validate the per-user pairing key before registering the helper.
    fn prepare_helper_pairing(&self) -> Result<(), String> {
        Ok(())
    }
    /// True only when `stop_gateway` performs and verifies privileged cleanup
    /// through the authenticated helper. The app's own unprivileged residual
    /// reads may then be `Unknown` (permission), but definite residue still
    /// fails the stop. Fakes default to false so their residual checks remain
    /// authoritative.
    fn helper_performs_privileged_cleanup(&self) -> bool {
        false
    }
    fn stop_gateway(&self) -> Result<GatewayStopReport, String>;
    fn remove_path(&self, path: &Path) -> Result<(), String>;
}

/// Verified SMAppService registration state (macOS) or a conservative unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceRegistration {
    /// Registered with launchd but not loaded; starting will load it.
    NotRegistered,
    /// Registered and enabled.
    Enabled,
    /// Registered but waiting for the user's approval in System Settings.
    RequiresApproval,
    /// No daemon plist with this name exists in the signed app bundle.
    NotFound,
    /// The registration could not be determined; never treated as success.
    Unknown(String),
}

impl ServiceRegistration {
    pub fn is_enabled(&self) -> bool {
        matches!(self, Self::Enabled)
    }

    pub fn requires_approval(&self) -> bool {
        matches!(self, Self::RequiresApproval)
    }

    pub fn is_installed(&self) -> bool {
        matches!(self, Self::Enabled | Self::RequiresApproval)
    }
}

/// Error from a detailed helper probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperProbeError {
    pub code: String,
    pub detail: String,
    pub status: Option<HelperServiceStatus>,
}

impl HelperProbeError {
    pub fn is_version_mismatch(&self) -> bool {
        matches!(
            self.code.as_str(),
            "helper_version_mismatch"
                | "helper_runtime_version_mismatch"
                | "helper_protocol_mismatch"
        )
    }
}

/// Thin Objective-C runtime bridge to `SMAppService` (ServiceManagement).
///
/// Only the three fixed daemon operations are exposed. There is no generic
/// message send, no shell, no `sudo`, no LaunchDaemon bootstrap fallback. A
/// nil/denied/failed ObjC result maps to an explicit failure so the caller can
/// never present "installed" without a verified probe.
#[cfg(target_os = "macos")]
mod macos_bridge {
    use super::ServiceRegistration;
    use std::ffi::{CString, c_char, c_void};
    use std::ptr;

    type Obj = *mut c_void;
    type MsgSendNoArgStatus = unsafe extern "C" fn(Obj, Obj) -> isize;
    type MsgSendId = unsafe extern "C" fn(Obj, Obj, Obj) -> Obj;
    type MsgSendCString = unsafe extern "C" fn(Obj, Obj, *const c_char) -> Obj;
    type MsgSendBoolErr = unsafe extern "C" fn(Obj, Obj, *mut Obj) -> i8;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Obj;
        fn sel_registerName(name: *const c_char) -> Obj;
        fn objc_msgSend();
    }

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "ServiceManagement", kind = "framework")]
    unsafe extern "C" {}

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct BridgeFailure {
        pub(super) stage: &'static str,
        pub(super) code: isize,
    }

    fn selector(name: &str) -> Obj {
        let c = CString::new(name).expect("static selector");
        unsafe { sel_registerName(c.as_ptr()) }
    }

    fn class(name: &str) -> Obj {
        let c = CString::new(name).expect("static class");
        unsafe { objc_getClass(c.as_ptr()) }
    }

    unsafe fn send_id(receiver: Obj, sel: Obj, arg: Obj) -> Obj {
        let send: MsgSendId = unsafe { std::mem::transmute(objc_msgSend as *const () as usize) };
        unsafe { send(receiver, sel, arg) }
    }

    unsafe fn send_cstring(receiver: Obj, sel: Obj, arg: *const c_char) -> Obj {
        let send: MsgSendCString =
            unsafe { std::mem::transmute(objc_msgSend as *const () as usize) };
        unsafe { send(receiver, sel, arg) }
    }

    unsafe fn send_status(receiver: Obj, sel: Obj) -> isize {
        let send: MsgSendNoArgStatus =
            unsafe { std::mem::transmute(objc_msgSend as *const () as usize) };
        unsafe { send(receiver, sel) }
    }

    unsafe fn send_bool_error(receiver: Obj, sel: Obj, error: *mut Obj) -> i8 {
        let send: MsgSendBoolErr =
            unsafe { std::mem::transmute(objc_msgSend as *const () as usize) };
        unsafe { send(receiver, sel, error) }
    }

    unsafe fn daemon_service(plist_name: &'static str) -> Result<Obj, BridgeFailure> {
        let service_class = class("SMAppService");
        let string_class = class("NSString");
        if service_class.is_null() || string_class.is_null() {
            return Err(BridgeFailure {
                stage: "objc_class",
                code: 0,
            });
        }
        let plist = CString::new(plist_name).map_err(|_| BridgeFailure {
            stage: "plist_name",
            code: 0,
        })?;
        let name = unsafe {
            send_cstring(
                string_class,
                selector("stringWithUTF8String:"),
                plist.as_ptr(),
            )
        };
        if name.is_null() {
            return Err(BridgeFailure {
                stage: "nsstring",
                code: 0,
            });
        }
        let service =
            unsafe { send_id(service_class, selector("daemonServiceWithPlistName:"), name) };
        if service.is_null() {
            Err(BridgeFailure {
                stage: "daemon_service",
                code: 0,
            })
        } else {
            Ok(service)
        }
    }

    pub(super) fn registration_status(
        plist_name: &'static str,
    ) -> Result<ServiceRegistration, String> {
        let service = unsafe { daemon_service(plist_name) }
            .map_err(|failure| format!("SMAppService {} setup failed", failure.stage))?;
        let raw = unsafe { send_status(service, selector("status")) };
        Ok(match raw {
            0 => ServiceRegistration::NotRegistered,
            1 => ServiceRegistration::Enabled,
            2 => ServiceRegistration::RequiresApproval,
            3 => ServiceRegistration::NotFound,
            other => {
                ServiceRegistration::Unknown(format!("unrecognised SMAppService status {other}"))
            }
        })
    }

    fn error_code(error: Obj) -> isize {
        if error.is_null() {
            0
        } else {
            unsafe { send_status(error, selector("code")) }
        }
    }

    pub(super) fn register_daemon(plist_name: &'static str) -> Result<(), BridgeFailure> {
        let service = unsafe { daemon_service(plist_name) }.map_err(|failure| failure)?;
        let mut error: Obj = ptr::null_mut();
        let ok =
            unsafe { send_bool_error(service, selector("registerAndReturnError:"), &mut error) };
        if ok != 0 {
            Ok(())
        } else {
            Err(BridgeFailure {
                stage: "register",
                code: error_code(error),
            })
        }
    }

    pub(super) fn unregister_daemon(plist_name: &'static str) -> Result<(), BridgeFailure> {
        let service = unsafe { daemon_service(plist_name) }.map_err(|failure| failure)?;
        let mut error: Obj = ptr::null_mut();
        let ok =
            unsafe { send_bool_error(service, selector("unregisterAndReturnError:"), &mut error) };
        if ok != 0 {
            Ok(())
        } else {
            Err(BridgeFailure {
                stage: "unregister",
                code: error_code(error),
            })
        }
    }
}

/// Real host. It never runs `sudo`, a terminal, or an arbitrary privileged
/// shell. Probes use allowlisted read-only/system commands; privileged state
/// changes go through SMAppService and the authenticated helper IPC only.
pub struct RealHostSystem {
    data_dir: PathBuf,
    socket_path: PathBuf,
    versions: HelperClientVersions,
}

impl RealHostSystem {
    pub fn new() -> Self {
        Self::with_data_dir(proxybot_engine::platform::data_dir())
    }

    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        Self::with_bundled(data_dir, &default_bundled_versions())
    }

    pub fn with_bundled(data_dir: impl Into<PathBuf>, bundled: &BundledVersions) -> Self {
        Self {
            data_dir: data_dir.into(),
            socket_path: PathBuf::from(HELPER_SOCKET_PATH),
            versions: HelperClientVersions::bundled(bundled),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn helper_socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Ask the installed helper to start the transparent gateway through the
    /// authenticated protocol. Returns only on success; any transport/version/
    /// operation failure is an error the caller reports without claiming start.
    pub fn request_start_gateway(&self) -> Result<(), String> {
        #[cfg(unix)]
        {
            let secret = load_helper_secret(&self.data_dir)?;
            // MIN-99: capture and sign an immutable snapshot of the live
            // persistent device registry immediately before asking the helper
            // to start. The helper verifies this snapshot against its own
            // read-only registry view and reconciles the devices file through
            // the same shared rules flow as the direct backend.
            proxybot_engine::gateway::device_snapshot::write_live_snapshot(&self.data_dir, &secret)
                .map_err(|error| format!("无法读取当前设备列表，网关未启动：{error}"))?;
            match helper_ipc_call_at(
                &self.socket_path,
                &secret,
                HelperOperation::StartTransparentGateway,
                &self.versions,
                current_unix_ms(),
            ) {
                Ok(HelperOutcome::Started) | Ok(HelperOutcome::AlreadyRunning) => Ok(()),
                Ok(_) => Err("helper returned an unexpected start outcome".into()),
                Err(failure) => Err(format!(
                    "helper start failed ({}): {}",
                    failure.code, failure.detail
                )),
            }
        }
        #[cfg(not(unix))]
        {
            Err("gateway start is only supported on macOS".into())
        }
    }
}

impl Default for RealHostSystem {
    fn default() -> Self {
        Self::new()
    }
}

/// Decide whether unregistering the daemon requires authenticated helper-state
/// cleanup first. Only an actually enabled/loaded daemon may own root state;
/// a RequiresApproval daemon has never run, so its unregister must not depend
/// on an unreachable helper. Enabled daemons fail closed if helper cleanup
/// fails, before SMAppService is unregistered.
fn authorize_daemon_unregister(
    status: ServiceRegistration,
    cleanup_state: impl FnOnce() -> Result<(), String>,
    unregister: impl FnOnce() -> Result<(), AuthorizationOutcome>,
) -> AuthorizationOutcome {
    match status {
        ServiceRegistration::Enabled => {
            if cleanup_state().is_err() {
                return AuthorizationOutcome::Failed {
                    detail: "helper uninstall-state cleanup failed before daemon unregister".into(),
                };
            }
            match unregister() {
                Ok(()) => AuthorizationOutcome::Authorized,
                Err(outcome) => outcome,
            }
        }
        ServiceRegistration::RequiresApproval => match unregister() {
            Ok(()) => AuthorizationOutcome::Authorized,
            Err(outcome) => outcome,
        },
        ServiceRegistration::NotRegistered | ServiceRegistration::NotFound => {
            AuthorizationOutcome::Authorized
        }
        ServiceRegistration::Unknown(_) => AuthorizationOutcome::Failed {
            detail: "daemon unregister registration status unknown".into(),
        },
    }
}

impl HostSystem for RealHostSystem {
    fn is_macos(&self) -> bool {
        cfg!(target_os = "macos")
    }

    fn run_command(&self, spec: &CommandSpec) -> Result<CommandOutput, String> {
        if !program_is_allowed(spec.program) {
            return Err(format!(
                "command program is not allowlisted: {}",
                spec.program
            ));
        }
        let output = Command::new(spec.program)
            .args(&spec.args)
            .output()
            .map_err(|error| format!("run {} ({}): {error}", spec.program, spec.purpose))?;
        Ok(CommandOutput {
            success: output.status.success(),
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn read_text(&self, path: &Path) -> Result<Option<String>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("read {}: {error}", path.display())),
        }
    }

    fn path_exists(&self, path: &Path) -> Result<bool, String> {
        match std::fs::symlink_metadata(path) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("stat {}: {error}", path.display())),
        }
    }

    fn helper_status(&self) -> Result<HelperServiceStatus, String> {
        self.helper_probe()
            .map_err(|error| format!("{}: {}", error.code, error.detail))
    }

    fn helper_probe(&self) -> Result<HelperServiceStatus, HelperProbeError> {
        let secret = load_helper_secret(&self.data_dir).map_err(|detail| HelperProbeError {
            code: "helper_pairing_unavailable".into(),
            detail,
            status: None,
        })?;
        let now_ms = current_unix_ms();
        match helper_ipc_call_at(
            &self.socket_path,
            &secret,
            HelperOperation::QueryStatus,
            &self.versions,
            now_ms,
        ) {
            Ok(HelperOutcome::Status(status)) => Ok(status),
            Ok(_) => Err(HelperProbeError {
                code: "helper_ipc_protocol_error".into(),
                detail: "helper returned a non-status outcome for a status query".into(),
                status: None,
            }),
            Err(failure) => Err(HelperProbeError {
                code: failure.code,
                detail: failure.detail,
                status: failure.status,
            }),
        }
    }

    fn service_registration(&self) -> Result<ServiceRegistration, String> {
        #[cfg(target_os = "macos")]
        {
            macos_bridge::registration_status(HELPER_PLIST_NAME)
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(ServiceRegistration::NotFound)
        }
    }

    fn prepare_helper_pairing(&self) -> Result<(), String> {
        load_or_create_helper_secret(&self.data_dir).map(|_| ())
    }

    fn helper_performs_privileged_cleanup(&self) -> bool {
        cfg!(unix)
    }

    fn request_system_authorization(
        &self,
        action: SystemAuthorizationAction,
    ) -> AuthorizationOutcome {
        #[cfg(target_os = "macos")]
        {
            let status = match macos_bridge::registration_status(HELPER_PLIST_NAME) {
                Ok(status) => status,
                Err(detail) => {
                    return AuthorizationOutcome::Failed {
                        detail: format!("{} ({detail})", action.internal_name()),
                    };
                }
            };
            if matches!(status, ServiceRegistration::Unknown(_)) {
                return AuthorizationOutcome::Failed {
                    detail: format!("{} (registration status unknown)", action.internal_name()),
                };
            }
            let bridge_failure = |failure: macos_bridge::BridgeFailure| {
                if failure.code == 1 || failure.code == 2 {
                    AuthorizationOutcome::Denied
                } else {
                    AuthorizationOutcome::Failed {
                        detail: format!(
                            "SMAppService {} failed (stage={}, code={})",
                            action.internal_name(),
                            failure.stage,
                            failure.code
                        ),
                    }
                }
            };
            match action {
                SystemAuthorizationAction::RegisterDaemon => match status {
                    ServiceRegistration::Enabled => AuthorizationOutcome::Authorized,
                    ServiceRegistration::RequiresApproval => {
                        AuthorizationOutcome::UserInteractionRequired
                    }
                    ServiceRegistration::NotRegistered | ServiceRegistration::NotFound => {
                        match macos_bridge::register_daemon(HELPER_PLIST_NAME) {
                            Ok(()) => AuthorizationOutcome::Authorized,
                            Err(failure) => bridge_failure(failure),
                        }
                    }
                    ServiceRegistration::Unknown(_) => AuthorizationOutcome::Failed {
                        detail: format!("{} (registration status unknown)", action.internal_name()),
                    },
                },
                SystemAuthorizationAction::UpgradeDaemon => {
                    // Never unregister the working old daemon before the new
                    // registration succeeds: a failed/denied upgrade must leave
                    // the previously usable helper registered. `register`
                    // refreshes the existing registration on success.
                    match macos_bridge::register_daemon(HELPER_PLIST_NAME) {
                        Ok(()) => AuthorizationOutcome::Authorized,
                        Err(failure) => bridge_failure(failure),
                    }
                }
                SystemAuthorizationAction::UnregisterDaemon => authorize_daemon_unregister(
                    status,
                    || {
                        let secret = load_helper_secret(&self.data_dir).map_err(|_| {
                            "helper uninstall-state authorization is unavailable".to_string()
                        })?;
                        match helper_ipc_call_at(
                            &self.socket_path,
                            &secret,
                            HelperOperation::UninstallService,
                            &self.versions,
                            current_unix_ms(),
                        ) {
                            Ok(HelperOutcome::UninstallAuthorized) => Ok(()),
                            Ok(_) => {
                                Err("helper uninstall-state returned an unexpected outcome".into())
                            }
                            Err(failure) => {
                                Err(format!("helper uninstall-state failed ({})", failure.code))
                            }
                        }
                    },
                    || {
                        macos_bridge::unregister_daemon(HELPER_PLIST_NAME)
                            .map_err(|failure| bridge_failure(failure))
                    },
                ),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = action;
            AuthorizationOutcome::Unavailable {
                detail: format!(
                    "{BLOCKED_SYSTEM_AUTHORIZATION} (action={})",
                    action.internal_name()
                ),
            }
        }
    }

    fn stop_gateway(&self) -> Result<GatewayStopReport, String> {
        #[cfg(unix)]
        {
            let secret = load_helper_secret(&self.data_dir).map_err(|detail| {
                format!("privileged stop requires the installed helper: {detail}")
            })?;
            match helper_ipc_call_at(
                &self.socket_path,
                &secret,
                HelperOperation::StopTransparentGateway,
                &self.versions,
                current_unix_ms(),
            ) {
                Ok(HelperOutcome::Stopped) => Ok(GatewayStopReport::Stopped),
                Ok(HelperOutcome::AlreadyStopped) => Ok(GatewayStopReport::AlreadyStopped),
                Ok(_) => Err("helper returned an unexpected stop outcome".into()),
                Err(failure) => Err(format!(
                    "privileged stop failed ({}): {}",
                    failure.code, failure.detail
                )),
            }
        }
        #[cfg(not(unix))]
        {
            Err("gateway stop is only supported on macOS".into())
        }
    }

    fn remove_path(&self, path: &Path) -> Result<(), String> {
        let metadata = match std::fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("stat {}: {error}", path.display())),
        };
        let result = if metadata.is_dir() && !metadata.file_type().is_symlink() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        match result {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("remove {}: {error}", path.display())),
        }
    }
}

// ---------------------------------------------------------------------------
// Residual checks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidualCategory {
    PacketFilter,
    Forwarding,
    Routing,
    Tunnel,
    Dns,
    Listener,
    Service,
    InternalState,
}

impl ResidualCategory {
    /// Technical label for advanced diagnostics only.
    pub fn technical_label(self) -> &'static str {
        match self {
            Self::PacketFilter => "packet filter",
            Self::Forwarding => "forwarding",
            Self::Routing => "routing",
            Self::Tunnel => "tunnel",
            Self::Dns => "dns",
            Self::Listener => "listener",
            Self::Service => "service",
            Self::InternalState => "internal state",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidualItem {
    PfAnchorRules,
    PfAnchorFile,
    PfEnableReference,
    Ipv4Forwarding,
    Ipv6Forwarding,
    RoutingTableV4,
    RoutingTableV6,
    TunInterface,
    DnsListener,
    Listener { port: u16 },
    HandoffKey,
    HelperService,
    GatewayService,
}

impl ResidualItem {
    pub fn category(self) -> ResidualCategory {
        match self {
            Self::PfAnchorRules | Self::PfAnchorFile | Self::PfEnableReference => {
                ResidualCategory::PacketFilter
            }
            Self::Ipv4Forwarding | Self::Ipv6Forwarding => ResidualCategory::Forwarding,
            Self::RoutingTableV4 | Self::RoutingTableV6 => ResidualCategory::Routing,
            Self::TunInterface => ResidualCategory::Tunnel,
            Self::DnsListener => ResidualCategory::Dns,
            Self::Listener { .. } => ResidualCategory::Listener,
            Self::HelperService | Self::GatewayService => ResidualCategory::Service,
            Self::HandoffKey => ResidualCategory::InternalState,
        }
    }

    pub fn technical_name(self) -> String {
        match self {
            Self::PfAnchorRules => "pf anchor rules".into(),
            Self::PfAnchorFile => "pf anchor file".into(),
            Self::PfEnableReference => "pf enable reference".into(),
            Self::Ipv4Forwarding => "ipv4 forwarding".into(),
            Self::Ipv6Forwarding => "ipv6 forwarding".into(),
            Self::RoutingTableV4 => "routing table v4 default".into(),
            Self::RoutingTableV6 => "routing table v6 default".into(),
            Self::TunInterface => "tun interface".into(),
            Self::DnsListener => "dns listener".into(),
            Self::Listener { port } => format!("listener tcp/{port}"),
            Self::HandoffKey => "gateway handoff key".into(),
            Self::HelperService => "helper service".into(),
            Self::GatewayService => "legacy gateway service".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidualStatus {
    Clean,
    Present,
    Unknown,
}

impl ResidualStatus {
    pub fn is_clean(self) -> bool {
        matches!(self, Self::Clean)
    }

    pub fn technical_label(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Present => "present",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResidualCheck {
    pub item: ResidualItem,
    pub status: ResidualStatus,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResidualReport {
    pub checks: Vec<ResidualCheck>,
}

impl ResidualReport {
    /// Only an empty report is vacuously clean. Probes that cannot run the
    /// checks must return `ProbeOutcome::Unknown` instead of this value.
    pub fn clean() -> Self {
        Self { checks: Vec::new() }
    }

    pub fn from_checks(checks: Vec<ResidualCheck>) -> Self {
        Self { checks }
    }

    pub fn is_clean(&self) -> bool {
        self.checks
            .iter()
            .all(|check| check.status == ResidualStatus::Clean)
    }

    pub fn present_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| check.status == ResidualStatus::Present)
            .count()
    }

    pub fn unknown_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| check.status == ResidualStatus::Unknown)
            .count()
    }

    pub fn blocking(&self) -> Vec<&ResidualCheck> {
        self.checks
            .iter()
            .filter(|check| check.status != ResidualStatus::Clean)
            .collect()
    }

    /// Multi-line technical report for advanced diagnostics only.
    pub fn technical_summary(&self) -> String {
        if self.checks.is_empty() {
            return "no residual checks".into();
        }
        self.checks
            .iter()
            .map(|check| {
                format!(
                    "{} [{}]: {} ({})",
                    check.item.technical_name(),
                    check.item.category().technical_label(),
                    check.status.technical_label(),
                    check.detail
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidualScope {
    StopGateway,
    UninstallService,
}

fn command_output_ok(stdout: &str) -> CommandOutput {
    CommandOutput {
        success: true,
        exit_code: Some(0),
        stdout: stdout.to_string(),
        stderr: String::new(),
    }
}

fn launchctl_key(label: &str) -> String {
    format!("/bin/launchctl print system/{label}")
}

fn launchctl_loaded(host: &dyn HostSystem, label: &str) -> Result<bool, String> {
    let spec = CommandSpec::new(
        "query launchd service",
        "/bin/launchctl",
        ["print".to_string(), format!("system/{label}")],
    );
    let output = host.run_command(&spec)?;
    if output.success {
        return Ok(true);
    }
    let combined = output.combined().to_ascii_lowercase();
    if combined.contains("could not find service")
        || combined.contains("service not found")
        || combined.contains("no such process")
    {
        Ok(false)
    } else {
        Err(format!(
            "launchctl print {label} failed: {}",
            output.combined().trim()
        ))
    }
}

enum GatewayStateRead {
    Absent,
    Parsed(GatewayCleanupFacts),
    Unreadable(String),
}

fn read_gateway_state(host: &dyn HostSystem) -> GatewayStateRead {
    match host.read_text(Path::new(GATEWAY_STATE_FILE)) {
        Ok(Some(text)) => match GatewayCleanupFacts::parse_state_json(&text) {
            Ok(facts) => GatewayStateRead::Parsed(facts),
            Err(_) => GatewayStateRead::Unreadable("gateway state file is malformed".into()),
        },
        Ok(None) => GatewayStateRead::Absent,
        Err(error) => GatewayStateRead::Unreadable(error),
    }
}

fn check_pf_rules(host: &dyn HostSystem) -> ResidualCheck {
    let mut present_anchors = Vec::new();
    let mut unknown_anchors = Vec::new();
    for anchor in PF_ANCHORS {
        let spec = CommandSpec::new(
            "read pf anchor rules",
            "/sbin/pfctl",
            [
                "-a".to_string(),
                anchor.to_string(),
                "-s".to_string(),
                "rules".to_string(),
            ],
        );
        match host.run_command(&spec) {
            Ok(output) if output.success => {
                if !output.stdout.trim().is_empty() {
                    present_anchors.push(anchor);
                }
            }
            Ok(output) => unknown_anchors.push(format!("{anchor}: {}", output.combined().trim())),
            Err(error) => unknown_anchors.push(format!("{anchor}: {error}")),
        }
    }
    if !present_anchors.is_empty() {
        ResidualCheck {
            item: ResidualItem::PfAnchorRules,
            status: ResidualStatus::Present,
            detail: format!("anchors still loaded: {}", present_anchors.join(", ")),
        }
    } else if !unknown_anchors.is_empty() {
        ResidualCheck {
            item: ResidualItem::PfAnchorRules,
            status: ResidualStatus::Unknown,
            detail: unknown_anchors.join("; "),
        }
    } else {
        ResidualCheck {
            item: ResidualItem::PfAnchorRules,
            status: ResidualStatus::Clean,
            detail: format!("no rules in {} anchors", PF_ANCHORS.len()),
        }
    }
}

fn check_pf_anchor_file(host: &dyn HostSystem) -> ResidualCheck {
    match host.path_exists(Path::new(PF_ANCHOR_FILE)) {
        Ok(true) => ResidualCheck {
            item: ResidualItem::PfAnchorFile,
            status: ResidualStatus::Present,
            detail: format!("{PF_ANCHOR_FILE} still exists"),
        },
        Ok(false) => ResidualCheck {
            item: ResidualItem::PfAnchorFile,
            status: ResidualStatus::Clean,
            detail: format!("{PF_ANCHOR_FILE} absent"),
        },
        Err(error) => ResidualCheck {
            item: ResidualItem::PfAnchorFile,
            status: ResidualStatus::Unknown,
            detail: error,
        },
    }
}

fn check_pf_reference(state: &GatewayStateRead) -> ResidualCheck {
    match state {
        GatewayStateRead::Absent => ResidualCheck {
            item: ResidualItem::PfEnableReference,
            status: ResidualStatus::Clean,
            detail: "no gateway state file".into(),
        },
        GatewayStateRead::Unreadable(error) => ResidualCheck {
            item: ResidualItem::PfEnableReference,
            status: ResidualStatus::Unknown,
            detail: error.clone(),
        },
        GatewayStateRead::Parsed(facts) => {
            if facts.pf_enable_token_present || facts.pf_active {
                ResidualCheck {
                    item: ResidualItem::PfEnableReference,
                    status: ResidualStatus::Present,
                    detail: format!(
                        "gateway state records pf_active={} pf_enable_token_present={}",
                        facts.pf_active, facts.pf_enable_token_present
                    ),
                }
            } else {
                ResidualCheck {
                    item: ResidualItem::PfEnableReference,
                    status: ResidualStatus::Clean,
                    detail: "gateway state has no pf reference".into(),
                }
            }
        }
    }
}

fn check_forwarding(host: &dyn HostSystem, state: &GatewayStateRead) -> Vec<ResidualCheck> {
    let mut checks = Vec::new();
    for (item, sysctl_key, ipv6) in [
        (
            ResidualItem::Ipv4Forwarding,
            "net.inet.ip.forwarding",
            false,
        ),
        (
            ResidualItem::Ipv6Forwarding,
            "net.inet6.ip6.forwarding",
            true,
        ),
    ] {
        let spec = CommandSpec::new(
            "read ip forwarding",
            "/usr/sbin/sysctl",
            ["-n".to_string(), sysctl_key.to_string()],
        );
        let detail_base = format!("{sysctl_key}");
        let check = match host.run_command(&spec) {
            Ok(output) if output.success => {
                let current = output.stdout.trim().to_string();
                if current == "0" {
                    ResidualCheck {
                        item,
                        status: ResidualStatus::Clean,
                        detail: format!("{detail_base}=0"),
                    }
                } else {
                    match state {
                        GatewayStateRead::Absent => ResidualCheck {
                            item,
                            status: ResidualStatus::Unknown,
                            detail: format!(
                                "{detail_base}={current} but ProxyBot has no saved previous value"
                            ),
                        },
                        GatewayStateRead::Unreadable(error) => ResidualCheck {
                            item,
                            status: ResidualStatus::Unknown,
                            detail: format!("{detail_base}={current}; {error}"),
                        },
                        GatewayStateRead::Parsed(facts) => {
                            if ipv6 && !facts.ipv6_routing_active {
                                ResidualCheck {
                                    item,
                                    status: ResidualStatus::Clean,
                                    detail: format!(
                                        "{detail_base}={current}; gateway did not change IPv6 forwarding"
                                    ),
                                }
                            } else {
                                let saved = if ipv6 {
                                    facts.previous_forwarding6.trim()
                                } else {
                                    facts.previous_forwarding.trim()
                                };
                                if saved == current {
                                    ResidualCheck {
                                        item,
                                        status: ResidualStatus::Clean,
                                        detail: format!(
                                            "{detail_base}={current} matches saved previous value"
                                        ),
                                    }
                                } else if saved == "0" {
                                    ResidualCheck {
                                        item,
                                        status: ResidualStatus::Present,
                                        detail: format!(
                                            "{detail_base}={current} but gateway recorded previous 0"
                                        ),
                                    }
                                } else {
                                    ResidualCheck {
                                        item,
                                        status: ResidualStatus::Unknown,
                                        detail: format!(
                                            "{detail_base}={current} with saved value {:?}",
                                            saved
                                        ),
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(output) => ResidualCheck {
                item,
                status: ResidualStatus::Unknown,
                detail: format!("{detail_base}: {}", output.combined().trim()),
            },
            Err(error) => ResidualCheck {
                item,
                status: ResidualStatus::Unknown,
                detail: format!("{detail_base}: {error}"),
            },
        };
        checks.push(check);
    }
    checks
}

fn parse_route_interface(stdout: &str) -> Option<String> {
    stdout.lines().find_map(|line| {
        line.trim()
            .strip_prefix("interface:")
            .map(|value| value.trim().to_string())
    })
}

fn check_routing(host: &dyn HostSystem, state: &GatewayStateRead) -> Vec<ResidualCheck> {
    let mut checks = Vec::new();
    for (item, args, label) in [
        (
            ResidualItem::RoutingTableV4,
            vec!["-n".to_string(), "get".to_string(), "default".to_string()],
            "v4 default route",
        ),
        (
            ResidualItem::RoutingTableV6,
            vec![
                "-n".to_string(),
                "get".to_string(),
                "-inet6".to_string(),
                "default".to_string(),
            ],
            "v6 default route",
        ),
    ] {
        let spec = CommandSpec::new("read default route", "/sbin/route", args);
        let check = match host.run_command(&spec) {
            Ok(output) if output.success => {
                let interface = parse_route_interface(&output.stdout);
                match state {
                    GatewayStateRead::Unreadable(error) => ResidualCheck {
                        item,
                        status: ResidualStatus::Unknown,
                        detail: format!("{label}: {error}"),
                    },
                    GatewayStateRead::Parsed(facts) => {
                        let tun = facts.tun.trim();
                        if !tun.is_empty() && interface.as_deref() == Some(tun) {
                            ResidualCheck {
                                item,
                                status: ResidualStatus::Present,
                                detail: format!("{label} still points at {tun}"),
                            }
                        } else {
                            ResidualCheck {
                                item,
                                status: ResidualStatus::Clean,
                                detail: format!(
                                    "{label} interface={}",
                                    interface.as_deref().unwrap_or("<none>")
                                ),
                            }
                        }
                    }
                    GatewayStateRead::Absent => ResidualCheck {
                        item,
                        status: ResidualStatus::Clean,
                        detail: format!(
                            "{label} interface={} (no gateway tunnel recorded)",
                            interface.as_deref().unwrap_or("<none>")
                        ),
                    },
                }
            }
            Ok(output) => {
                let combined = output.combined().to_ascii_lowercase();
                if combined.contains("not in table") || combined.contains("no route") {
                    ResidualCheck {
                        item,
                        status: ResidualStatus::Clean,
                        detail: format!("{label}: not present"),
                    }
                } else {
                    ResidualCheck {
                        item,
                        status: ResidualStatus::Unknown,
                        detail: format!("{label}: {}", output.combined().trim()),
                    }
                }
            }
            Err(error) => ResidualCheck {
                item,
                status: ResidualStatus::Unknown,
                detail: format!("{label}: {error}"),
            },
        };
        checks.push(check);
    }
    checks
}

fn valid_utun_name(name: &str) -> bool {
    name.strip_prefix("utun").is_some_and(|digits| {
        !digits.is_empty() && digits.len() <= 6 && digits.chars().all(|ch| ch.is_ascii_digit())
    })
}

fn check_tun_interface(host: &dyn HostSystem, state: &GatewayStateRead) -> ResidualCheck {
    match state {
        GatewayStateRead::Absent => ResidualCheck {
            item: ResidualItem::TunInterface,
            status: ResidualStatus::Clean,
            detail: "no gateway tunnel recorded".into(),
        },
        GatewayStateRead::Unreadable(error) => ResidualCheck {
            item: ResidualItem::TunInterface,
            status: ResidualStatus::Unknown,
            detail: error.clone(),
        },
        GatewayStateRead::Parsed(facts) => {
            let tun = facts.tun.trim();
            if tun.is_empty() {
                return ResidualCheck {
                    item: ResidualItem::TunInterface,
                    status: ResidualStatus::Clean,
                    detail: "gateway state records no tunnel interface".into(),
                };
            }
            if !valid_utun_name(tun) {
                return ResidualCheck {
                    item: ResidualItem::TunInterface,
                    status: ResidualStatus::Unknown,
                    detail: format!("recorded tunnel name {tun:?} is not utunN"),
                };
            }
            let spec = CommandSpec::new(
                "query tunnel interface",
                "/sbin/ifconfig",
                [tun.to_string()],
            );
            match host.run_command(&spec) {
                Ok(output) if output.success => ResidualCheck {
                    item: ResidualItem::TunInterface,
                    status: ResidualStatus::Present,
                    detail: format!("{tun} still exists"),
                },
                Ok(output) => {
                    let combined = output.combined().to_ascii_lowercase();
                    if combined.contains("does not exist") || combined.contains("no such") {
                        ResidualCheck {
                            item: ResidualItem::TunInterface,
                            status: ResidualStatus::Clean,
                            detail: format!("{tun} absent"),
                        }
                    } else {
                        ResidualCheck {
                            item: ResidualItem::TunInterface,
                            status: ResidualStatus::Unknown,
                            detail: format!("{tun}: {}", output.combined().trim()),
                        }
                    }
                }
                Err(error) => ResidualCheck {
                    item: ResidualItem::TunInterface,
                    status: ResidualStatus::Unknown,
                    detail: format!("{tun}: {error}"),
                },
            }
        }
    }
}

fn lsof_process_lines(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

fn check_dns_listener(host: &dyn HostSystem) -> ResidualCheck {
    let spec = CommandSpec::new(
        "query dns listeners",
        "/usr/sbin/lsof",
        ["-nP".to_string(), "-iUDP:53".to_string()],
    );
    match host.run_command(&spec) {
        Ok(output) => {
            let combined = output.combined();
            if output.success || (!output.stdout.trim().is_empty()) {
                let matches: Vec<String> = lsof_process_lines(&output.stdout)
                    .into_iter()
                    .filter(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower.contains("sing-box")
                            || lower.contains("singbox")
                            || lower.contains("proxybot")
                    })
                    .collect();
                if matches.is_empty() {
                    ResidualCheck {
                        item: ResidualItem::DnsListener,
                        status: ResidualStatus::Clean,
                        detail: "no ProxyBot process listens on UDP/53".into(),
                    }
                } else {
                    ResidualCheck {
                        item: ResidualItem::DnsListener,
                        status: ResidualStatus::Present,
                        detail: format!(
                            "ProxyBot DNS listener still present: {}",
                            matches.join("; ")
                        ),
                    }
                }
            } else if combined.trim().is_empty() {
                ResidualCheck {
                    item: ResidualItem::DnsListener,
                    status: ResidualStatus::Clean,
                    detail: "no UDP/53 listener".into(),
                }
            } else {
                ResidualCheck {
                    item: ResidualItem::DnsListener,
                    status: ResidualStatus::Unknown,
                    detail: format!("lsof UDP/53 failed: {}", combined.trim()),
                }
            }
        }
        Err(error) => ResidualCheck {
            item: ResidualItem::DnsListener,
            status: ResidualStatus::Unknown,
            detail: error,
        },
    }
}

fn check_tcp_listener(host: &dyn HostSystem, port: u16) -> ResidualCheck {
    let spec = CommandSpec::new(
        "query tcp listener",
        "/usr/sbin/lsof",
        [
            "-nP".to_string(),
            format!("-iTCP:{port}"),
            "-sTCP:LISTEN".to_string(),
            "-t".to_string(),
        ],
    );
    let item = ResidualItem::Listener { port };
    match host.run_command(&spec) {
        Ok(output) => {
            if output.success && !output.stdout.trim().is_empty() {
                ResidualCheck {
                    item,
                    status: ResidualStatus::Present,
                    detail: format!("tcp/{port} still has a listening process"),
                }
            } else if !output.stderr.trim().is_empty() {
                ResidualCheck {
                    item,
                    status: ResidualStatus::Unknown,
                    detail: format!("lsof tcp/{port}: {}", output.stderr.trim()),
                }
            } else {
                ResidualCheck {
                    item,
                    status: ResidualStatus::Clean,
                    detail: format!("tcp/{port} not listening"),
                }
            }
        }
        Err(error) => ResidualCheck {
            item,
            status: ResidualStatus::Unknown,
            detail: format!("lsof tcp/{port}: {error}"),
        },
    }
}

fn check_handoff_key(host: &dyn HostSystem, state: &GatewayStateRead) -> ResidualCheck {
    match state {
        GatewayStateRead::Absent => ResidualCheck {
            item: ResidualItem::HandoffKey,
            status: ResidualStatus::Clean,
            detail: "no gateway state file".into(),
        },
        GatewayStateRead::Unreadable(error) => ResidualCheck {
            item: ResidualItem::HandoffKey,
            status: ResidualStatus::Unknown,
            detail: error.clone(),
        },
        GatewayStateRead::Parsed(facts) => {
            let path = facts.handoff_file.trim();
            if path.is_empty() {
                return ResidualCheck {
                    item: ResidualItem::HandoffKey,
                    status: ResidualStatus::Clean,
                    detail: "gateway state records no handoff file".into(),
                };
            }
            match host.path_exists(Path::new(path)) {
                Ok(true) => ResidualCheck {
                    item: ResidualItem::HandoffKey,
                    status: ResidualStatus::Present,
                    detail: format!("handoff key file still present: {path}"),
                },
                Ok(false) => ResidualCheck {
                    item: ResidualItem::HandoffKey,
                    status: ResidualStatus::Clean,
                    detail: "handoff key file removed".into(),
                },
                Err(error) => ResidualCheck {
                    item: ResidualItem::HandoffKey,
                    status: ResidualStatus::Unknown,
                    detail: error,
                },
            }
        }
    }
}

fn check_service(host: &dyn HostSystem, label: &str, item: ResidualItem) -> ResidualCheck {
    match launchctl_loaded(host, label) {
        Ok(true) => ResidualCheck {
            item,
            status: ResidualStatus::Present,
            detail: format!("{label} is still loaded"),
        },
        Ok(false) => ResidualCheck {
            item,
            status: ResidualStatus::Clean,
            detail: format!("{label} is not loaded"),
        },
        Err(error) => ResidualCheck {
            item,
            status: ResidualStatus::Unknown,
            detail: error,
        },
    }
}

fn check_legacy_gateway_service(host: &dyn HostSystem) -> ResidualCheck {
    match launchctl_loaded(host, LEGACY_GATEWAY_LABEL) {
        Ok(true) => ResidualCheck {
            item: ResidualItem::GatewayService,
            status: ResidualStatus::Present,
            detail: format!("{LEGACY_GATEWAY_LABEL} is still loaded"),
        },
        Ok(false) => match host.path_exists(Path::new(LEGACY_GATEWAY_PLIST)) {
            Ok(true) => ResidualCheck {
                item: ResidualItem::GatewayService,
                status: ResidualStatus::Present,
                detail: format!("{LEGACY_GATEWAY_PLIST} still exists"),
            },
            Ok(false) => ResidualCheck {
                item: ResidualItem::GatewayService,
                status: ResidualStatus::Clean,
                detail: format!("{LEGACY_GATEWAY_LABEL} not installed"),
            },
            Err(error) => ResidualCheck {
                item: ResidualItem::GatewayService,
                status: ResidualStatus::Unknown,
                detail: error,
            },
        },
        Err(error) => ResidualCheck {
            item: ResidualItem::GatewayService,
            status: ResidualStatus::Unknown,
            detail: error,
        },
    }
}

/// Ports whose listeners ProxyBot may own. The stop scope checks only the
/// gateway's transparent listener (the app owns its own proxy/CA/web listeners
/// while it is running); the uninstall scope checks every configured port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostServicePorts {
    pub transparent: u16,
    pub http_proxy: Option<u16>,
    pub ca: Option<u16>,
    pub web: Option<u16>,
}

impl HostServicePorts {
    pub fn new(transparent: u16) -> Self {
        Self {
            transparent,
            http_proxy: None,
            ca: None,
            web: None,
        }
    }

    pub fn with_app_listeners(
        transparent: u16,
        http_proxy: u16,
        ca: u16,
        web: Option<u16>,
    ) -> Self {
        Self {
            transparent,
            http_proxy: Some(http_proxy),
            ca: Some(ca),
            web,
        }
    }

    fn ports_for(self, scope: ResidualScope) -> Vec<u16> {
        let mut ports = Vec::new();
        if self.transparent != 0 {
            ports.push(self.transparent);
        }
        if scope == ResidualScope::UninstallService {
            for port in [self.http_proxy, self.ca, self.web].into_iter().flatten() {
                if port != 0 && !ports.contains(&port) {
                    ports.push(port);
                }
            }
        }
        ports
    }
}

/// Collect every ProxyBot residual check. Any unknown result makes the report
/// not clean: the caller must show "needs repair", never "stopped".
pub fn collect_residual_report(
    host: &dyn HostSystem,
    scope: ResidualScope,
    ports: HostServicePorts,
) -> ResidualReport {
    let state = read_gateway_state(host);
    let mut checks = Vec::new();
    checks.push(check_pf_rules(host));
    checks.push(check_pf_anchor_file(host));
    checks.push(check_pf_reference(&state));
    checks.extend(check_forwarding(host, &state));
    checks.extend(check_routing(host, &state));
    checks.push(check_tun_interface(host, &state));
    checks.push(check_dns_listener(host));
    for port in ports.ports_for(scope) {
        checks.push(check_tcp_listener(host, port));
    }
    checks.push(check_handoff_key(host, &state));
    if scope == ResidualScope::UninstallService {
        checks.push(check_service(
            host,
            HELPER_LABEL,
            ResidualItem::HelperService,
        ));
        checks.push(check_legacy_gateway_service(host));
    }
    ResidualReport::from_checks(checks)
}

// ---------------------------------------------------------------------------
// Probe
// ---------------------------------------------------------------------------

/// Probe installation/runtime facts including SMAppService registration.
///
/// A missing launchctl job with no registration is `installed = false`. A
/// launchctl failure that is not a definite "not found" is `Unknown`. The
/// helper status query failing means `helper_reachable = false`; a version
/// mismatch keeps the helper's own identity snapshot so the state is
/// `NeedsUpgrade`, not `Unknown`. Residual checks run only when the helper is
/// loaded or the gateway is reported running.
pub fn probe_host_service_detailed(
    host: &dyn HostSystem,
    _paths: &HelperPaths,
    bundled: &BundledVersions,
    ports: HostServicePorts,
) -> DetailedProbeOutcome {
    if !host.is_macos() {
        return DetailedProbeOutcome::Observed(HostServiceProbeReport {
            facts: ServiceFacts {
                platform_supported: false,
                installed: false,
                loaded: false,
                helper_reachable: false,
                gateway_running: false,
                installed_protocol_version: None,
                installed_helper_version: None,
                installed_runtime_version: None,
                bundled_helper_version: bundled.helper_version.clone(),
                bundled_runtime_version: bundled.runtime_version.clone(),
                residual: ResidualReport::clean(),
            },
            registration: ServiceRegistration::NotFound,
        });
    }

    let registration = match host.service_registration() {
        Ok(registration) => registration,
        Err(detail) => return DetailedProbeOutcome::Unknown { detail },
    };
    let loaded = match launchctl_loaded(host, HELPER_LABEL) {
        Ok(loaded) => loaded,
        Err(detail) => return DetailedProbeOutcome::Unknown { detail },
    };

    let (
        helper_reachable,
        installed_protocol_version,
        installed_helper_version,
        installed_runtime_version,
        gateway_running,
    ) = if loaded {
        match host.helper_probe() {
            Ok(status) => (
                true,
                Some(status.protocol_version),
                Some(status.helper_version),
                Some(status.runtime_version),
                status.gateway_running,
            ),
            Err(error) if error.is_version_mismatch() => match error.status {
                Some(status) => (
                    true,
                    Some(status.protocol_version),
                    Some(status.helper_version),
                    Some(status.runtime_version),
                    status.gateway_running,
                ),
                None => (false, None, None, None, false),
            },
            Err(_) => (false, None, None, None, false),
        }
    } else {
        (false, None, None, None, false)
    };

    let installed = loaded || registration.is_installed();
    // Residual checks are only meaningful/owned when the helper service is
    // loaded (or the gateway reports running). On a fresh Mac the app is not
    // privileged to read pf state, and treating an unreadable pf as residue
    // would misreport a first-run install as "needs repair". Stop/uninstall
    // execute the explicit residual report before probing.
    let residual = if gateway_running || !loaded {
        ResidualReport::clean()
    } else {
        collect_residual_report(host, ResidualScope::StopGateway, ports)
    };

    DetailedProbeOutcome::Observed(HostServiceProbeReport {
        facts: ServiceFacts {
            platform_supported: true,
            installed,
            loaded,
            helper_reachable,
            gateway_running,
            installed_protocol_version,
            installed_helper_version,
            installed_runtime_version,
            bundled_helper_version: bundled.helper_version.clone(),
            bundled_runtime_version: bundled.runtime_version.clone(),
            residual,
        },
        registration,
    })
}

/// Legacy/plain probe used by existing callers and tests; keeps only facts.
/// New code that drives the controller should use `probe_host_service_detailed`
/// so `RequiresApproval` is distinguished from "not installed".
pub fn probe_host_service(
    host: &dyn HostSystem,
    paths: &HelperPaths,
    bundled: &BundledVersions,
    ports: HostServicePorts,
) -> ProbeOutcome {
    match probe_host_service_detailed(host, paths, bundled, ports) {
        DetailedProbeOutcome::Observed(report) => ProbeOutcome::Observed(report.facts),
        DetailedProbeOutcome::Unknown { detail } => ProbeOutcome::Unknown { detail },
    }
}

// ---------------------------------------------------------------------------
// Data retention
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataCategory {
    ProfileAndRules,
    Certificates,
    History,
    Configuration,
}

impl DataCategory {
    pub const ALL: [DataCategory; 4] = [
        Self::ProfileAndRules,
        Self::Certificates,
        Self::History,
        Self::Configuration,
    ];

    pub fn user_label(self) -> &'static str {
        match self {
            Self::ProfileAndRules => "配置与规则",
            Self::Certificates => "证书",
            Self::History => "历史记录",
            Self::Configuration => "运行配置",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataItem {
    pub category: DataCategory,
    pub path: PathBuf,
}

/// Fixed data items under the ProxyBot profile directory. Only these can be
/// deleted by [`HostServiceExecutor::apply_data_policy`]; nothing is derived
/// from user/helper input.
pub fn data_items(data_dir: &Path) -> Vec<DataItem> {
    let item = |category, name: &str| DataItem {
        category,
        path: data_dir.join(name),
    };
    vec![
        item(DataCategory::ProfileAndRules, "rules"),
        item(DataCategory::ProfileAndRules, "rules.yaml"),
        item(DataCategory::Certificates, "ca.pem"),
        item(DataCategory::Certificates, "ca.key"),
        item(DataCategory::History, "history.sqlite"),
        item(DataCategory::History, "history.sqlite-wal"),
        item(DataCategory::History, "history.sqlite-shm"),
        item(DataCategory::Configuration, "gateway.json"),
        item(DataCategory::Configuration, "quic-policy"),
        item(DataCategory::Configuration, HELPER_KEY_FILE),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDisposition {
    pub policy: DataRetentionPolicy,
    pub applied: bool,
    pub removed: Vec<DataCategory>,
    pub retained: Vec<DataCategory>,
    pub failed: Vec<(DataCategory, String)>,
}

impl DataDisposition {
    fn not_applied(policy: DataRetentionPolicy) -> Self {
        Self {
            policy,
            applied: false,
            removed: Vec::new(),
            retained: Vec::new(),
            failed: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Execution layer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceOperationOutcome {
    /// Re-probed and verified. `state` is derived from the verified facts.
    Completed {
        state: HostServiceState,
        facts: ServiceFacts,
    },
    /// macOS must show the system authorization prompt.
    NeedsAuthorization { detail: String },
    /// The user declined or cancelled the system authorization.
    AuthorizationDenied,
    /// A step failed and/or residue remains.
    Failed {
        step: &'static str,
        detail: String,
        residual: ResidualReport,
    },
    /// The required macOS bridge is not available in this build.
    Blocked { detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallOutcome {
    pub service: ServiceOperationOutcome,
    pub data: DataDisposition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryTrigger {
    SystemWake,
    NetworkChanged(NetworkChange),
    HelperCrashed,
    UncleanShutdown,
}

/// Result of a real recovery attempt. `Recovered` maps onto the controller's
/// `RecoveryCompleted` event, `Observed`/`NeedsAuthorization` onto a detailed
/// probe, and `Failed` onto `ProbeFailed` (never an optimistic Running).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryOutcome {
    Recovered {
        gateway_running: bool,
        residual: ResidualReport,
        facts: ServiceFacts,
        registration: ServiceRegistration,
    },
    NeedsAuthorization {
        detail: String,
        report: HostServiceProbeReport,
    },
    Observed {
        report: HostServiceProbeReport,
    },
    Failed {
        step: &'static str,
        detail: String,
        residual: ResidualReport,
    },
}

pub struct HostServiceExecutor<'a> {
    host: &'a dyn HostSystem,
}

impl<'a> HostServiceExecutor<'a> {
    pub fn new(host: &'a dyn HostSystem) -> Self {
        Self { host }
    }

    pub fn probe(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> ProbeOutcome {
        probe_host_service(self.host, paths, bundled, ports)
    }

    pub fn probe_detailed(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> DetailedProbeOutcome {
        probe_host_service_detailed(self.host, paths, bundled, ports)
    }

    pub fn residual_report(&self, scope: ResidualScope, ports: HostServicePorts) -> ResidualReport {
        collect_residual_report(self.host, scope, ports)
    }

    fn probe_observed_detailed(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> Result<HostServiceProbeReport, ServiceOperationOutcome> {
        match self.probe_detailed(paths, bundled, ports) {
            DetailedProbeOutcome::Observed(report) => Ok(report),
            DetailedProbeOutcome::Unknown { detail } => Err(ServiceOperationOutcome::Failed {
                step: "probe",
                detail,
                residual: self.residual_report(ResidualScope::StopGateway, ports),
            }),
        }
    }

    fn authorization_failure(
        action: SystemAuthorizationAction,
        outcome: AuthorizationOutcome,
    ) -> Option<ServiceOperationOutcome> {
        match outcome {
            AuthorizationOutcome::Authorized => None,
            AuthorizationOutcome::Denied => Some(ServiceOperationOutcome::AuthorizationDenied),
            AuthorizationOutcome::UserInteractionRequired => {
                Some(ServiceOperationOutcome::NeedsAuthorization {
                    detail: format!(
                        "system authorization is required for {} via {}",
                        action.internal_name(),
                        action.system_api()
                    ),
                })
            }
            AuthorizationOutcome::Unavailable { detail } => {
                Some(ServiceOperationOutcome::Blocked { detail })
            }
            AuthorizationOutcome::Failed { detail } => Some(ServiceOperationOutcome::Failed {
                step: "system-authorization",
                detail,
                residual: ResidualReport::clean(),
            }),
        }
    }

    fn verify_installed_current(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> Option<(HostServiceState, ServiceFacts)> {
        let report = match self.probe_detailed(paths, bundled, ports) {
            DetailedProbeOutcome::Observed(report) => report,
            DetailedProbeOutcome::Unknown { .. } => return None,
        };
        let facts = report.facts;
        if !facts.installed
            || !facts.helper_reachable
            || !facts.residual.is_clean()
            || !facts.versions_match()
        {
            return None;
        }
        let state = reconcile_facts_with_registration(&facts, &report.registration);
        if matches!(
            state,
            HostServiceState::Installed | HostServiceState::Running
        ) {
            Some((state, facts))
        } else {
            None
        }
    }

    fn verify_after_change(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
        step: &'static str,
    ) -> ServiceOperationOutcome {
        match self.probe_detailed(paths, bundled, ports) {
            DetailedProbeOutcome::Observed(report) => {
                let facts = report.facts;
                let state = reconcile_facts_with_registration(&facts, &report.registration);
                if matches!(
                    state,
                    HostServiceState::Installed | HostServiceState::Running
                ) {
                    ServiceOperationOutcome::Completed { state, facts }
                } else if state == HostServiceState::NeedsAuthorization {
                    ServiceOperationOutcome::NeedsAuthorization {
                        detail: "macOS is waiting for the user to allow the background service in System Settings".into(),
                    }
                } else {
                    let residual = facts.residual.clone();
                    ServiceOperationOutcome::Failed {
                        step,
                        detail: format!(
                            "service was not confirmed installed, reachable and version-compatible (observed state {})",
                            state.internal_name()
                        ),
                        residual,
                    }
                }
            }
            DetailedProbeOutcome::Unknown { detail } => ServiceOperationOutcome::Failed {
                step,
                detail,
                residual: self.residual_report(ResidualScope::StopGateway, ports),
            },
        }
    }

    fn verify_bundled(&self, paths: &HelperPaths) -> Option<ServiceOperationOutcome> {
        for (purpose, path) in [
            ("verify-bundled-helper", &paths.helper_program),
            ("verify-bundled-plist", &paths.plist_path),
        ] {
            match self.host.path_exists(path) {
                Ok(true) => {}
                Ok(false) => {
                    return Some(ServiceOperationOutcome::Failed {
                        step: purpose,
                        detail: format!("bundled component is missing: {}", path.display()),
                        residual: ResidualReport::clean(),
                    });
                }
                Err(error) => {
                    return Some(ServiceOperationOutcome::Failed {
                        step: purpose,
                        detail: error,
                        residual: ResidualReport::clean(),
                    });
                }
            }
        }
        None
    }

    /// Install/register the helper. Idempotent when the current helper is
    /// already verified. Authorization is requested only through the system
    /// bridge; a missing bridge returns `Blocked` and never claims installed.
    pub fn install(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> ServiceOperationOutcome {
        if let Err(detail) = self.host.prepare_helper_pairing() {
            return ServiceOperationOutcome::Failed {
                step: "prepare-helper-pairing",
                detail,
                residual: ResidualReport::clean(),
            };
        }
        if let Some(failed) = self.verify_bundled(paths) {
            return failed;
        }
        if let Some((state, facts)) = self.verify_installed_current(paths, bundled, ports) {
            return ServiceOperationOutcome::Completed { state, facts };
        }
        if let DetailedProbeOutcome::Observed(report) = self.probe_detailed(paths, bundled, ports) {
            if report.registration.requires_approval() {
                return ServiceOperationOutcome::NeedsAuthorization {
                    detail: "macOS is waiting for the user to allow the background service in System Settings".into(),
                };
            }
        }
        match self.stop_idempotent(paths, bundled, ports) {
            ServiceOperationOutcome::Completed { .. } => {}
            other => return other,
        }
        let action = SystemAuthorizationAction::RegisterDaemon;
        if let Some(failure) =
            Self::authorization_failure(action, self.host.request_system_authorization(action))
        {
            return failure;
        }
        self.verify_after_change(paths, bundled, ports, "verify-install")
    }

    /// Upgrade the helper/runtime to the bundled versions. An already-current
    /// helper is a verified no-op.
    pub fn upgrade(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> ServiceOperationOutcome {
        if let Err(detail) = self.host.prepare_helper_pairing() {
            return ServiceOperationOutcome::Failed {
                step: "prepare-helper-pairing",
                detail,
                residual: ResidualReport::clean(),
            };
        }
        if let Some(failed) = self.verify_bundled(paths) {
            return failed;
        }
        let report = match self.probe_observed_detailed(paths, bundled, ports) {
            Ok(report) => report,
            Err(outcome) => return outcome,
        };
        let facts = report.facts;
        if !facts.installed {
            return ServiceOperationOutcome::Failed {
                step: "verify-installed",
                detail: "background service is not installed".into(),
                residual: facts.residual,
            };
        }
        let state = reconcile_facts_with_registration(&facts, &report.registration);
        if facts.helper_reachable
            && facts.residual.is_clean()
            && facts.versions_match()
            && matches!(
                state,
                HostServiceState::Installed | HostServiceState::Running
            )
        {
            return ServiceOperationOutcome::Completed { state, facts };
        }
        if report.registration.requires_approval() {
            return ServiceOperationOutcome::NeedsAuthorization {
                detail: "macOS is waiting for the user to allow the background service in System Settings".into(),
            };
        }
        match self.stop_idempotent(paths, bundled, ports) {
            ServiceOperationOutcome::Completed { .. } => {}
            other => return other,
        }
        let action = SystemAuthorizationAction::UpgradeDaemon;
        if let Some(failure) =
            Self::authorization_failure(action, self.host.request_system_authorization(action))
        {
            return failure;
        }
        self.verify_after_change(paths, bundled, ports, "verify-upgrade")
    }

    /// Idempotent stop: stop the gateway, then verify network cleanup and
    /// service facts. A failed stop or any `Present`/`Unknown` residual is a
    /// failure, never a clean stop.
    pub fn stop_idempotent(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> ServiceOperationOutcome {
        let pre_stop = self.probe_detailed(paths, bundled, ports);
        // Fresh install path: the helper is not registered, the gateway is not
        // running and no gateway state exists, so there is nothing of ours to
        // clean. Unprivileged pf reads on a fresh Mac would otherwise report
        // "unknown" (chicken-and-egg before the helper exists).
        if let DetailedProbeOutcome::Observed(report) = &pre_stop {
            if !report.facts.installed
                && !report.facts.gateway_running
                && matches!(read_gateway_state(self.host), GatewayStateRead::Absent)
            {
                let state = reconcile_facts_with_registration(&report.facts, &report.registration);
                return ServiceOperationOutcome::Completed {
                    state,
                    facts: report.facts.clone(),
                };
            }
        }
        if let Err(detail) = self.host.stop_gateway() {
            return ServiceOperationOutcome::Failed {
                step: "stop-gateway",
                detail,
                residual: self.residual_report(ResidualScope::StopGateway, ports),
            };
        }
        let residual = self.residual_report(ResidualScope::StopGateway, ports);
        let trusted_helper_cleanup =
            self.host.helper_performs_privileged_cleanup() && residual.present_count() == 0;
        if !residual.is_clean() && !trusted_helper_cleanup {
            return ServiceOperationOutcome::Failed {
                step: "cleanup-network",
                detail: "network settings are still present or could not be verified after stop"
                    .into(),
                residual,
            };
        }
        match self.probe_detailed(paths, bundled, ports) {
            DetailedProbeOutcome::Observed(report) => {
                let mut facts = report.facts;
                if facts.gateway_running {
                    return ServiceOperationOutcome::Failed {
                        step: "verify-stop",
                        detail: "gateway still reports running after stop".into(),
                        residual: facts.residual.clone(),
                    };
                }
                if trusted_helper_cleanup && facts.residual.present_count() == 0 {
                    // Root helper verified owned-state cleanup; the app's
                    // unprivileged reads may be Unknown (permission only).
                    facts.residual = ResidualReport::clean();
                }
                if !facts.residual.is_clean() {
                    return ServiceOperationOutcome::Failed {
                        step: "verify-stop",
                        detail: "network cleanup could not be verified".into(),
                        residual: facts.residual.clone(),
                    };
                }
                let state = reconcile_facts_with_registration(&facts, &report.registration);
                ServiceOperationOutcome::Completed { state, facts }
            }
            DetailedProbeOutcome::Unknown { detail } => ServiceOperationOutcome::Failed {
                step: "verify-stop",
                detail,
                residual,
            },
        }
    }

    /// Uninstall: stop + verify cleanup, unregister through the system bridge,
    /// verify removal, then apply the data policy. If any service step fails,
    /// data is not touched.
    pub fn uninstall(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
        data_dir: &Path,
        policy: DataRetentionPolicy,
    ) -> UninstallOutcome {
        match self.stop_idempotent(paths, bundled, ports) {
            ServiceOperationOutcome::Completed { .. } => {}
            other => {
                return UninstallOutcome {
                    service: other,
                    data: DataDisposition::not_applied(policy),
                };
            }
        }
        let action = SystemAuthorizationAction::UnregisterDaemon;
        if let Some(failure) =
            Self::authorization_failure(action, self.host.request_system_authorization(action))
        {
            return UninstallOutcome {
                service: failure,
                data: DataDisposition::not_applied(policy),
            };
        }
        let residual = self.residual_report(ResidualScope::UninstallService, ports);
        let trusted_helper_cleanup =
            self.host.helper_performs_privileged_cleanup() && residual.present_count() == 0;
        match self.host.service_registration() {
            Ok(ServiceRegistration::NotRegistered) | Ok(ServiceRegistration::NotFound) => {}
            Ok(ServiceRegistration::Enabled) | Ok(ServiceRegistration::RequiresApproval) => {
                return UninstallOutcome {
                    service: ServiceOperationOutcome::Failed {
                        step: "verify-uninstall",
                        detail: "background service is still registered with the system".into(),
                        residual,
                    },
                    data: DataDisposition::not_applied(policy),
                };
            }
            Ok(ServiceRegistration::Unknown(detail)) | Err(detail) => {
                return UninstallOutcome {
                    service: ServiceOperationOutcome::Failed {
                        step: "verify-uninstall",
                        detail,
                        residual,
                    },
                    data: DataDisposition::not_applied(policy),
                };
            }
        }
        match launchctl_loaded(self.host, HELPER_LABEL) {
            Ok(false) => {}
            Ok(true) => {
                return UninstallOutcome {
                    service: ServiceOperationOutcome::Failed {
                        step: "verify-uninstall",
                        detail: "background service is still registered".into(),
                        residual,
                    },
                    data: DataDisposition::not_applied(policy),
                };
            }
            Err(detail) => {
                return UninstallOutcome {
                    service: ServiceOperationOutcome::Failed {
                        step: "verify-uninstall",
                        detail,
                        residual,
                    },
                    data: DataDisposition::not_applied(policy),
                };
            }
        }
        if !residual.is_clean() && !trusted_helper_cleanup {
            return UninstallOutcome {
                service: ServiceOperationOutcome::Failed {
                    step: "verify-uninstall",
                    detail: "residual service or network state remains".into(),
                    residual,
                },
                data: DataDisposition::not_applied(policy),
            };
        }
        let data = self.apply_data_policy(data_dir, policy);
        if !data.failed.is_empty() {
            return UninstallOutcome {
                service: ServiceOperationOutcome::Failed {
                    step: "apply-data-policy",
                    detail: "some data could not be removed".into(),
                    residual,
                },
                data,
            };
        }
        match self.probe_detailed(paths, bundled, ports) {
            DetailedProbeOutcome::Observed(report) => UninstallOutcome {
                service: ServiceOperationOutcome::Completed {
                    state: HostServiceState::Uninstalled,
                    facts: report.facts,
                },
                data,
            },
            DetailedProbeOutcome::Unknown { detail } => UninstallOutcome {
                service: ServiceOperationOutcome::Failed {
                    step: "verify-uninstall",
                    detail,
                    residual,
                },
                data,
            },
        }
    }

    /// Apply the uninstall data policy to the fixed data items. KeepData is the
    /// default and deletes nothing.
    pub fn apply_data_policy(
        &self,
        data_dir: &Path,
        policy: DataRetentionPolicy,
    ) -> DataDisposition {
        match policy {
            DataRetentionPolicy::KeepData => DataDisposition {
                policy,
                applied: true,
                removed: Vec::new(),
                retained: DataCategory::ALL.to_vec(),
                failed: Vec::new(),
            },
            DataRetentionPolicy::DeleteData => {
                let items = data_items(data_dir);
                let mut removed = Vec::new();
                let mut failed = Vec::new();
                for category in DataCategory::ALL {
                    let mut category_failed = false;
                    for item in items.iter().filter(|item| item.category == category) {
                        if let Err(error) = self.host.remove_path(&item.path) {
                            category_failed = true;
                            failed.push((category, format!("{}: {error}", item.path.display())));
                        }
                    }
                    if !category_failed {
                        removed.push(category);
                    }
                }
                let retained = DataCategory::ALL
                    .into_iter()
                    .filter(|category| !removed.contains(category))
                    .collect();
                DataDisposition {
                    policy,
                    applied: failed.is_empty(),
                    removed,
                    retained,
                    failed,
                }
            }
        }
    }

    /// Real recovery wiring for sleep/wake, network (including LAN IP) changes,
    /// helper crashes and unclean app/helper shutdown. The helper process is
    /// kept alive by launchd (`KeepAlive`); this method waits for the verified
    /// probe rather than assuming restart, and never falls back to sudo/terminal.
    pub fn recover(
        &self,
        trigger: RecoveryTrigger,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> RecoveryOutcome {
        let report = match self.probe_observed_detailed(paths, bundled, ports) {
            Ok(report) => report,
            Err(ServiceOperationOutcome::Failed {
                step,
                detail,
                residual,
                ..
            }) => {
                return RecoveryOutcome::Failed {
                    step,
                    detail,
                    residual,
                };
            }
            Err(ServiceOperationOutcome::Blocked { detail }) => {
                return RecoveryOutcome::Failed {
                    step: "recovery-blocked",
                    detail,
                    residual: ResidualReport::clean(),
                };
            }
            Err(_) => {
                return RecoveryOutcome::Failed {
                    step: "probe",
                    detail: "unexpected probe outcome during recovery".into(),
                    residual: ResidualReport::clean(),
                };
            }
        };
        let state = reconcile_facts_with_registration(&report.facts, &report.registration);
        let healthy = matches!(
            state,
            HostServiceState::Installed | HostServiceState::Running
        ) && report.facts.helper_reachable
            && report.facts.residual.is_clean()
            && report.facts.versions_match();

        match trigger {
            RecoveryTrigger::HelperCrashed => {
                if healthy {
                    RecoveryOutcome::Recovered {
                        gateway_running: report.facts.gateway_running,
                        residual: ResidualReport::clean(),
                        facts: report.facts,
                        registration: report.registration,
                    }
                } else if state == HostServiceState::NeedsAuthorization {
                    RecoveryOutcome::NeedsAuthorization {
                        detail: "background service is waiting for system approval".into(),
                        report,
                    }
                } else {
                    RecoveryOutcome::Failed {
                        step: "helper-restart",
                        detail: format!(
                            "helper did not become reachable after its crash (observed state {})",
                            state.internal_name()
                        ),
                        residual: ResidualReport::clean(),
                    }
                }
            }
            RecoveryTrigger::SystemWake | RecoveryTrigger::NetworkChanged(_) => match state {
                HostServiceState::Installed | HostServiceState::Running if healthy => {
                    RecoveryOutcome::Recovered {
                        gateway_running: report.facts.gateway_running,
                        residual: ResidualReport::clean(),
                        facts: report.facts,
                        registration: report.registration,
                    }
                }
                HostServiceState::NeedsAuthorization => RecoveryOutcome::NeedsAuthorization {
                    detail: "background service is waiting for system approval".into(),
                    report,
                },
                HostServiceState::NeedsUpgrade => RecoveryOutcome::Observed { report },
                _ if report.facts.gateway_running || !report.facts.residual.is_clean() => {
                    match self.stop_idempotent(paths, bundled, ports) {
                        ServiceOperationOutcome::Completed { facts, .. } => {
                            RecoveryOutcome::Recovered {
                                gateway_running: false,
                                residual: facts.residual.clone(),
                                facts,
                                registration: report.registration,
                            }
                        }
                        ServiceOperationOutcome::Failed {
                            step,
                            detail,
                            residual,
                        } => RecoveryOutcome::Failed {
                            step,
                            detail,
                            residual,
                        },
                        ServiceOperationOutcome::NeedsAuthorization { detail } => {
                            RecoveryOutcome::NeedsAuthorization { detail, report }
                        }
                        ServiceOperationOutcome::Blocked { detail } => RecoveryOutcome::Failed {
                            step: "recovery-blocked",
                            detail,
                            residual: ResidualReport::clean(),
                        },
                        ServiceOperationOutcome::AuthorizationDenied => RecoveryOutcome::Failed {
                            step: "recovery-authorization",
                            detail: "system authorization was denied".into(),
                            residual: ResidualReport::clean(),
                        },
                    }
                }
                _ => RecoveryOutcome::Observed { report },
            },
            RecoveryTrigger::UncleanShutdown => match state {
                HostServiceState::Installed | HostServiceState::Running if healthy => {
                    RecoveryOutcome::Recovered {
                        gateway_running: report.facts.gateway_running,
                        residual: ResidualReport::clean(),
                        facts: report.facts,
                        registration: report.registration,
                    }
                }
                HostServiceState::NeedsAuthorization => RecoveryOutcome::NeedsAuthorization {
                    detail: "background service is waiting for system approval".into(),
                    report,
                },
                _ => match self.stop_idempotent(paths, bundled, ports) {
                    ServiceOperationOutcome::Completed { facts, .. } => {
                        RecoveryOutcome::Recovered {
                            gateway_running: false,
                            residual: facts.residual.clone(),
                            facts,
                            registration: report.registration,
                        }
                    }
                    ServiceOperationOutcome::Failed {
                        step,
                        detail,
                        residual,
                    } => RecoveryOutcome::Failed {
                        step,
                        detail,
                        residual,
                    },
                    ServiceOperationOutcome::NeedsAuthorization { detail } => {
                        RecoveryOutcome::NeedsAuthorization { detail, report }
                    }
                    ServiceOperationOutcome::Blocked { detail } => RecoveryOutcome::Failed {
                        step: "recovery-blocked",
                        detail,
                        residual: ResidualReport::clean(),
                    },
                    ServiceOperationOutcome::AuthorizationDenied => RecoveryOutcome::Failed {
                        step: "recovery-authorization",
                        detail: "system authorization was denied".into(),
                        residual: ResidualReport::clean(),
                    },
                },
            },
        }
    }
}

impl fmt::Debug for HostServiceExecutor<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostServiceExecutor")
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    // ---------- fake host ----------

    struct FakeHost {
        macos: bool,
        commands: RefCell<HashMap<String, Result<CommandOutput, String>>>,
        texts: RefCell<HashMap<String, Result<Option<String>, String>>>,
        paths: RefCell<HashMap<String, Result<bool, String>>>,
        helper: RefCell<Result<HelperServiceStatus, String>>,
        registration: RefCell<ServiceRegistration>,
        helper_probe_error: RefCell<Option<HelperProbeError>>,
        unregister_registration: RefCell<Option<ServiceRegistration>>,
        privileged_cleanup: Cell<bool>,
        authorization: RefCell<AuthorizationOutcome>,
        authorized_helper: RefCell<Option<HelperServiceStatus>>,
        unregister_command: RefCell<Option<Result<CommandOutput, String>>>,
        stop: RefCell<Result<GatewayStopReport, String>>,
        stop_updates_gateway: Cell<bool>,
        removed: RefCell<Vec<PathBuf>>,
        calls: RefCell<Vec<String>>,
        auth_calls: RefCell<Vec<SystemAuthorizationAction>>,
        stop_calls: Cell<usize>,
    }

    fn command_key(spec: &CommandSpec) -> String {
        if spec.args.is_empty() {
            spec.program.to_string()
        } else {
            format!("{} {}", spec.program, spec.args.join(" "))
        }
    }

    fn text_key(path: &Path) -> String {
        path.display().to_string()
    }

    fn ok_cmd(stdout: &str) -> Result<CommandOutput, String> {
        Ok(command_output_ok(stdout))
    }

    fn failed_cmd(stderr: &str) -> Result<CommandOutput, String> {
        Ok(CommandOutput {
            success: false,
            exit_code: Some(1),
            stdout: String::new(),
            stderr: stderr.to_string(),
        })
    }

    fn not_found(label: &str) -> Result<CommandOutput, String> {
        failed_cmd(&format!(
            "Could not find service \"{label}\" in domain for system"
        ))
    }

    fn ok_status(gateway_running: bool) -> HelperServiceStatus {
        HelperServiceStatus {
            protocol_version: HELPER_PROTOCOL_VERSION,
            helper_version: "1.0.0".into(),
            runtime_version: "0.5.0".into(),
            gateway_running,
            helper_instance_id: None,
        }
    }

    fn bundled() -> BundledVersions {
        BundledVersions::new("1.0.0", "0.5.0")
    }

    fn test_paths() -> HelperPaths {
        HelperPaths::for_app_bundle("/Applications/ProxyBot.app")
    }

    impl FakeHost {
        fn healthy(paths: &HelperPaths) -> Self {
            let fake = Self {
                macos: true,
                commands: RefCell::new(HashMap::new()),
                texts: RefCell::new(HashMap::new()),
                paths: RefCell::new(HashMap::new()),
                helper: RefCell::new(Err(BLOCKED_HELPER_IPC.to_string())),
                registration: RefCell::new(ServiceRegistration::NotRegistered),
                helper_probe_error: RefCell::new(None),
                unregister_registration: RefCell::new(None),
                privileged_cleanup: Cell::new(false),
                authorization: RefCell::new(AuthorizationOutcome::Unavailable {
                    detail: BLOCKED_SYSTEM_AUTHORIZATION.to_string(),
                }),
                authorized_helper: RefCell::new(None),
                unregister_command: RefCell::new(None),
                stop: RefCell::new(Ok(GatewayStopReport::NotRunning)),
                stop_updates_gateway: Cell::new(true),
                removed: RefCell::new(Vec::new()),
                calls: RefCell::new(Vec::new()),
                auth_calls: RefCell::new(Vec::new()),
                stop_calls: Cell::new(0),
            };
            fake.set_command(&launchctl_key(HELPER_LABEL), not_found(HELPER_LABEL));
            for anchor in PF_ANCHORS {
                fake.set_command(&format!("/sbin/pfctl -a {anchor} -s rules"), ok_cmd(""));
            }
            fake.set_command("/usr/sbin/sysctl -n net.inet.ip.forwarding", ok_cmd("0\n"));
            fake.set_command(
                "/usr/sbin/sysctl -n net.inet6.ip6.forwarding",
                ok_cmd("0\n"),
            );
            fake.set_command(
                "/sbin/route -n get default",
                ok_cmd("route to: default\ndestination: default\ngateway: 192.168.1.1\ninterface: en0\n"),
            );
            fake.set_command(
                "/sbin/route -n get -inet6 default",
                failed_cmd("route: writing to routing socket: not in table\n"),
            );
            fake.set_command("/usr/sbin/lsof -nP -iUDP:53", failed_cmd(""));
            for port in [8088u16, 8089, 8090] {
                fake.set_command(
                    &format!("/usr/sbin/lsof -nP -iTCP:{port} -sTCP:LISTEN -t"),
                    failed_cmd(""),
                );
            }
            fake.set_command(
                &launchctl_key(LEGACY_GATEWAY_LABEL),
                not_found(LEGACY_GATEWAY_LABEL),
            );
            fake.set_text(GATEWAY_STATE_FILE, Ok(None));
            fake.set_path(PF_ANCHOR_FILE, Ok(false));
            fake.set_path(LEGACY_GATEWAY_PLIST, Ok(false));
            fake.set_path(&paths.helper_program.display().to_string(), Ok(true));
            fake.set_path(&paths.plist_path.display().to_string(), Ok(true));
            fake
        }

        fn set_command(&self, key: &str, result: Result<CommandOutput, String>) {
            self.commands.borrow_mut().insert(key.to_string(), result);
        }

        fn set_text(&self, path: &str, result: Result<Option<String>, String>) {
            self.texts.borrow_mut().insert(path.to_string(), result);
        }

        fn set_path(&self, path: &str, result: Result<bool, String>) {
            self.paths.borrow_mut().insert(path.to_string(), result);
        }

        fn set_loaded(&self, loaded: bool, status: Option<HelperServiceStatus>) {
            if loaded {
                self.set_command(
                    &launchctl_key(HELPER_LABEL),
                    ok_cmd("service = {\n\tstate = running\n}\n"),
                );
                match status {
                    Some(status) => *self.helper.borrow_mut() = Ok(status),
                    None => *self.helper.borrow_mut() = Err(BLOCKED_HELPER_IPC.to_string()),
                }
                *self.registration.borrow_mut() = ServiceRegistration::Enabled;
            } else {
                self.set_command(&launchctl_key(HELPER_LABEL), not_found(HELPER_LABEL));
                *self.helper.borrow_mut() = Err(BLOCKED_HELPER_IPC.to_string());
                *self.registration.borrow_mut() = ServiceRegistration::NotRegistered;
            }
        }

        fn set_authorization(&self, outcome: AuthorizationOutcome) {
            *self.authorization.borrow_mut() = outcome;
        }

        fn with_authorization(
            self,
            outcome: AuthorizationOutcome,
            authorized_helper: Option<HelperServiceStatus>,
        ) -> Self {
            *self.authorization.borrow_mut() = outcome;
            *self.authorized_helper.borrow_mut() = authorized_helper;
            self
        }

        fn set_stop(&self, result: Result<GatewayStopReport, String>) {
            *self.stop.borrow_mut() = result;
        }

        fn set_state_json(&self, json: &str) {
            self.set_text(GATEWAY_STATE_FILE, Ok(Some(json.to_string())));
        }

        fn command_calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }

        fn auth_call_count(&self) -> usize {
            self.auth_calls.borrow().len()
        }
    }

    impl HostSystem for FakeHost {
        fn is_macos(&self) -> bool {
            self.macos
        }

        fn run_command(&self, spec: &CommandSpec) -> Result<CommandOutput, String> {
            let key = command_key(spec);
            self.calls.borrow_mut().push(key.clone());
            match self.commands.borrow().get(&key).cloned() {
                Some(result) => result,
                None => Err(format!("fake: unscripted command {key}")),
            }
        }

        fn read_text(&self, path: &Path) -> Result<Option<String>, String> {
            self.calls
                .borrow_mut()
                .push(format!("read {}", path.display()));
            match self.texts.borrow().get(&text_key(path)).cloned() {
                Some(result) => result,
                None => Ok(None),
            }
        }

        fn path_exists(&self, path: &Path) -> Result<bool, String> {
            self.calls
                .borrow_mut()
                .push(format!("exists {}", path.display()));
            match self.paths.borrow().get(&text_key(path)).cloned() {
                Some(result) => result,
                None => Ok(false),
            }
        }

        fn helper_status(&self) -> Result<HelperServiceStatus, String> {
            self.helper.borrow().clone()
        }

        fn service_registration(&self) -> Result<ServiceRegistration, String> {
            Ok(self.registration.borrow().clone())
        }

        fn helper_probe(&self) -> Result<HelperServiceStatus, HelperProbeError> {
            if let Some(error) = self.helper_probe_error.borrow().clone() {
                return Err(error);
            }
            self.helper_status().map_err(|detail| HelperProbeError {
                code: "helper_ipc_unavailable".into(),
                detail,
                status: None,
            })
        }

        fn prepare_helper_pairing(&self) -> Result<(), String> {
            Ok(())
        }

        fn helper_performs_privileged_cleanup(&self) -> bool {
            self.privileged_cleanup.get()
        }

        fn request_system_authorization(
            &self,
            action: SystemAuthorizationAction,
        ) -> AuthorizationOutcome {
            self.auth_calls.borrow_mut().push(action);
            let outcome = self.authorization.borrow().clone();
            if outcome == AuthorizationOutcome::Authorized {
                match action {
                    SystemAuthorizationAction::RegisterDaemon
                    | SystemAuthorizationAction::UpgradeDaemon => {
                        if let Some(status) = self.authorized_helper.borrow().clone() {
                            self.set_command(
                                &launchctl_key(HELPER_LABEL),
                                ok_cmd("service = {\n\tstate = running\n}\n"),
                            );
                            *self.helper.borrow_mut() = Ok(status);
                            *self.registration.borrow_mut() = ServiceRegistration::Enabled;
                        }
                    }
                    SystemAuthorizationAction::UnregisterDaemon => {
                        let result = match self.unregister_command.borrow().clone() {
                            Some(result) => result,
                            None => not_found(HELPER_LABEL),
                        };
                        self.set_command(&launchctl_key(HELPER_LABEL), result);
                        *self.helper.borrow_mut() = Err(BLOCKED_HELPER_IPC.to_string());
                        *self.registration.borrow_mut() = self
                            .unregister_registration
                            .borrow()
                            .clone()
                            .unwrap_or(ServiceRegistration::NotRegistered);
                    }
                }
            }
            outcome
        }

        fn stop_gateway(&self) -> Result<GatewayStopReport, String> {
            self.stop_calls.set(self.stop_calls.get() + 1);
            let result = self.stop.borrow().clone();
            if self.stop_updates_gateway.get() {
                let current = self.helper.borrow().clone();
                if let Ok(status) = current {
                    let mut updated = status;
                    updated.gateway_running = false;
                    *self.helper.borrow_mut() = Ok(updated);
                }
            }
            result
        }

        fn remove_path(&self, path: &Path) -> Result<(), String> {
            self.removed.borrow_mut().push(path.to_path_buf());
            Ok(())
        }
    }

    fn observed(fake: &FakeHost, paths: &HelperPaths) -> ServiceFacts {
        match probe_host_service(fake, paths, &bundled(), HostServicePorts::new(8089)) {
            ProbeOutcome::Observed(facts) => facts,
            ProbeOutcome::Unknown { detail } => panic!("probe unknown: {detail}"),
        }
    }

    fn facts(installed: bool, helper_reachable: bool, gateway_running: bool) -> ServiceFacts {
        ServiceFacts {
            platform_supported: true,
            installed,
            loaded: installed,
            helper_reachable,
            gateway_running,
            installed_protocol_version: if helper_reachable {
                Some(HELPER_PROTOCOL_VERSION)
            } else {
                None
            },
            installed_helper_version: if helper_reachable {
                Some("1.0.0".into())
            } else {
                None
            },
            installed_runtime_version: if helper_reachable {
                Some("0.5.0".into())
            } else {
                None
            },
            bundled_helper_version: "1.0.0".into(),
            bundled_runtime_version: "0.5.0".into(),
            residual: ResidualReport::clean(),
        }
    }

    // ---------- state machine tests ----------

    #[test]
    fn fresh_probe_is_not_installed_and_never_claims_success() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let mut controller = HostServiceController::new();
        let transition = controller.apply_probe(probe_host_service(
            &fake,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        ));
        assert_eq!(transition.to, HostServiceState::NotInstalled);
        assert_eq!(transition.view.status, HostUserStatus::NotReady);
        assert_eq!(transition.view.status_label, "未准备");
        assert_eq!(
            transition.view.primary.as_ref().map(|button| button.label),
            Some("开始")
        );
        assert!(transition.view.secondary.is_none());
        // Fresh host: no privileged pf sweep is attempted before the helper exists.
        assert!(
            fake.command_calls()
                .iter()
                .all(|call| !call.starts_with("/sbin/pfctl"))
        );
    }

    #[test]
    fn first_authorization_is_requested_not_assumed() {
        let mut controller = HostServiceController::new();
        let transition = controller.apply(HostServiceEvent::AuthorizationRequested);
        assert_eq!(transition.to, HostServiceState::Authorizing);
        assert_eq!(
            transition.action,
            HostServiceAction::RequestSystemAuthorization
        );
        assert_eq!(transition.view.status, HostUserStatus::NeedsAuthorization);
        assert_eq!(
            transition.view.primary.as_ref().map(|button| button.label),
            Some("等待授权…")
        );
        assert_eq!(
            transition
                .view
                .primary
                .as_ref()
                .map(|button| button.enabled),
            Some(false)
        );

        let denied = controller.apply(HostServiceEvent::AuthorizationCompleted { granted: false });
        assert_eq!(denied.to, HostServiceState::NeedsAuthorization);
        assert_eq!(
            denied.view.primary.as_ref().map(|button| button.label),
            Some("授权后台服务")
        );
        assert_eq!(
            denied.view.secondary.as_ref().map(|button| button.label),
            Some("改用 HTTP 代理")
        );
    }

    #[test]
    fn granted_authorization_still_requires_verified_probe() {
        let mut controller = HostServiceController::new();
        controller.apply(HostServiceEvent::AuthorizationRequested);
        let granted = controller.apply(HostServiceEvent::AuthorizationCompleted { granted: true });
        assert_eq!(granted.to, HostServiceState::Recovering);
        assert_eq!(granted.action, HostServiceAction::VerifyInstallation);
        assert!(granted.view.message.contains("正在准备后台服务"));
        assert_eq!(granted.view.status, HostUserStatus::Recovering);
        assert_eq!(
            granted.view.primary.as_ref().map(|button| button.enabled),
            Some(false)
        );

        let verified = controller.apply(HostServiceEvent::Probe(facts(true, true, false)));
        assert_eq!(verified.to, HostServiceState::Installed);
        assert_eq!(verified.view.notice, Some("后台服务已准备好"));
        assert!(verified.changed);
    }

    #[test]
    fn start_and_stop_require_verified_events() {
        let mut controller = HostServiceController::new();
        controller.apply(HostServiceEvent::Probe(facts(true, true, false)));
        let start = controller.apply(HostServiceEvent::StartRequested);
        assert_eq!(start.to, HostServiceState::Recovering);
        assert_eq!(start.action, HostServiceAction::StartGateway);
        assert_eq!(start.view.status, HostUserStatus::Recovering);
        assert_eq!(
            start.view.primary.as_ref().map(|button| button.enabled),
            Some(false)
        );
        let running = controller.apply(HostServiceEvent::GatewayStartedVerified);
        assert_eq!(running.to, HostServiceState::Running);
        assert_eq!(running.view.status, HostUserStatus::Connected);
        assert_eq!(
            running.view.primary.as_ref().map(|button| button.label),
            Some("停止并恢复")
        );

        let stop = controller.apply(HostServiceEvent::StopRequested);
        assert_eq!(stop.to, HostServiceState::Recovering);
        assert_eq!(stop.action, HostServiceAction::StopGatewayAndCleanup);
        let stopped = controller.apply(HostServiceEvent::StopCompleted {
            residual: ResidualReport::clean(),
        });
        assert_eq!(stopped.to, HostServiceState::Installed);
        assert_eq!(stopped.view.notice, Some("已停止并恢复网络设置"));
        assert_eq!(stopped.view.status, HostUserStatus::Stopped);
    }

    #[test]
    fn stop_completed_with_residue_or_unknown_is_repair_needed() {
        let mut controller = HostServiceController::new();
        controller.apply(HostServiceEvent::Probe(facts(true, true, true)));
        controller.apply(HostServiceEvent::StopRequested);
        let report = ResidualReport::from_checks(vec![ResidualCheck {
            item: ResidualItem::Ipv4Forwarding,
            status: ResidualStatus::Present,
            detail: "net.inet.ip.forwarding=1".into(),
        }]);
        let transition = controller.apply(HostServiceEvent::StopCompleted { residual: report });
        assert_eq!(transition.to, HostServiceState::RepairNeeded);
        assert_eq!(
            transition.view.message,
            "自动恢复失败，部分网络设置可能还保留着。"
        );
        assert_eq!(transition.view.status, HostUserStatus::Degraded);
        assert_eq!(
            transition.view.primary.as_ref().map(|button| button.label),
            Some("修复后台服务")
        );
        assert!(
            transition
                .view
                .technical_detail
                .as_deref()
                .unwrap_or("")
                .contains("ipv4 forwarding")
        );

        let unknown = ResidualReport::from_checks(vec![ResidualCheck {
            item: ResidualItem::DnsListener,
            status: ResidualStatus::Unknown,
            detail: "lsof failed".into(),
        }]);
        assert!(!unknown.is_clean());
    }

    #[test]
    fn app_exit_honours_continue_or_stop_preference() {
        let mut continue_controller =
            HostServiceController::with_preferences(HostServicePreferences {
                quit_behavior: QuitBehavior::ContinueInBackground,
                data_retention: DataRetentionPolicy::KeepData,
            });
        continue_controller.apply(HostServiceEvent::Probe(facts(true, true, true)));
        let exit = continue_controller.apply(HostServiceEvent::AppExiting);
        assert_eq!(exit.to, HostServiceState::Running);
        assert_eq!(exit.action, HostServiceAction::None);
        assert!(!exit.changed);

        let mut stop_controller = HostServiceController::new();
        assert_eq!(
            stop_controller.preferences().quit_behavior,
            QuitBehavior::StopOnExit
        );
        stop_controller.apply(HostServiceEvent::Probe(facts(true, true, true)));
        let exit = stop_controller.apply(HostServiceEvent::AppExiting);
        assert_eq!(exit.to, HostServiceState::Recovering);
        assert_eq!(exit.action, HostServiceAction::StopGatewayAndCleanup);
    }

    #[test]
    fn sleep_wake_network_changes_and_lan_ip_changes_reconcile() {
        for event in [
            HostServiceEvent::SystemWake,
            HostServiceEvent::NetworkChanged(NetworkChange::WifiWiredSwitch),
            HostServiceEvent::NetworkChanged(NetworkChange::LanIpChanged),
        ] {
            let mut controller = HostServiceController::new();
            controller.apply(HostServiceEvent::Probe(facts(true, true, true)));
            let sleeping = controller.apply(HostServiceEvent::SystemSleeping);
            assert_eq!(sleeping.to, HostServiceState::Running);
            let transition = controller.apply(event);
            assert_eq!(transition.to, HostServiceState::Recovering);
            assert_eq!(transition.action, HostServiceAction::ReconcileNetwork);
            assert_eq!(
                transition
                    .view
                    .primary
                    .as_ref()
                    .map(|button| button.enabled),
                Some(false)
            );
            let recovered = controller.apply(HostServiceEvent::RecoveryCompleted {
                gateway_running: true,
                residual: ResidualReport::clean(),
            });
            assert_eq!(recovered.to, HostServiceState::Running);
        }
    }

    #[test]
    fn recovery_failure_with_residual_never_reports_running() {
        let mut controller = HostServiceController::new();
        controller.apply(HostServiceEvent::Probe(facts(true, true, true)));
        controller.apply(HostServiceEvent::NetworkChanged(
            NetworkChange::WifiWiredSwitch,
        ));
        let report = ResidualReport::from_checks(vec![ResidualCheck {
            item: ResidualItem::PfAnchorRules,
            status: ResidualStatus::Present,
            detail: "anchor rules still loaded".into(),
        }]);
        let failed = controller.apply(HostServiceEvent::RecoveryCompleted {
            gateway_running: true,
            residual: report,
        });
        assert_eq!(failed.to, HostServiceState::RepairNeeded);
        assert_eq!(failed.view.status, HostUserStatus::Degraded);
        assert_eq!(
            failed.view.message,
            "自动恢复失败，部分网络设置可能还保留着。"
        );

        let clean_stopped = controller.apply(HostServiceEvent::Probe(facts(true, true, false)));
        assert_eq!(clean_stopped.to, HostServiceState::Installed);
    }

    #[test]
    fn port_occupied_shows_specific_user_message() {
        let mut controller = HostServiceController::new();
        controller.apply(HostServiceEvent::Probe(facts(true, true, true)));
        let transition = controller.apply(HostServiceEvent::PortOccupied { port: 8089 });
        assert_eq!(transition.to, HostServiceState::RepairNeeded);
        assert_eq!(
            transition.view.message,
            "端口 8089 被占用，请在设置中换一个端口。"
        );
        assert_eq!(
            transition.view.primary.as_ref().map(|button| button.action),
            Some(HostUiAction::OpenSettings)
        );
    }

    #[test]
    fn helper_crash_restarts_and_application_crash_reconciles() {
        let mut controller = HostServiceController::new();
        controller.apply(HostServiceEvent::Probe(facts(true, true, true)));
        let crashed = controller.apply(HostServiceEvent::HelperCrashed);
        assert_eq!(crashed.to, HostServiceState::Recovering);
        assert_eq!(crashed.action, HostServiceAction::RestartHelperAndReconcile);
        let recovered = controller.apply(HostServiceEvent::RecoveryCompleted {
            gateway_running: true,
            residual: ResidualReport::clean(),
        });
        assert_eq!(recovered.to, HostServiceState::Running);

        let mut after_crash = HostServiceController::new();
        after_crash.apply(HostServiceEvent::Probe(facts(true, true, false)));
        let unclean = after_crash.apply(HostServiceEvent::UncleanShutdownDetected);
        assert_eq!(unclean.to, HostServiceState::Recovering);
        assert_eq!(unclean.action, HostServiceAction::ReconcileAfterCrash);
        let probe = after_crash.apply(HostServiceEvent::Probe(facts(true, true, true)));
        assert_eq!(probe.to, HostServiceState::Running);
    }

    #[test]
    fn upgrade_is_required_on_version_mismatch_and_verified_after() {
        let mut mismatch = facts(true, true, false);
        mismatch.installed_helper_version = Some("0.9.0".into());
        let mut controller = HostServiceController::new();
        let detected = controller.apply(HostServiceEvent::Probe(mismatch));
        assert_eq!(detected.to, HostServiceState::NeedsUpgrade);
        assert_eq!(detected.view.status, HostUserStatus::Degraded);
        assert_eq!(
            detected.view.primary.as_ref().map(|button| button.label),
            Some("更新后台服务")
        );
        let upgrading = controller.apply(HostServiceEvent::UpgradeRequested);
        assert_eq!(upgrading.to, HostServiceState::Upgrading);
        assert_eq!(upgrading.action, HostServiceAction::UpgradeService);
        let mut still_old = facts(true, true, false);
        still_old.installed_helper_version = Some("0.9.0".into());
        let done = controller.apply(HostServiceEvent::UpgradeCompleted(still_old));
        assert_eq!(done.to, HostServiceState::NeedsUpgrade);
        assert_ne!(done.view.notice, Some("后台服务已更新"));

        let mut ok = HostServiceController::new();
        ok.apply(HostServiceEvent::Probe(facts(true, true, false)));
        ok.apply(HostServiceEvent::UpgradeDetected);
        assert_eq!(ok.state(), HostServiceState::NeedsUpgrade);
        ok.apply(HostServiceEvent::UpgradeRequested);
        let done = ok.apply(HostServiceEvent::UpgradeCompleted(facts(true, true, false)));
        assert_eq!(done.to, HostServiceState::Installed);
        assert_eq!(done.view.notice, Some("后台服务已更新"));
    }

    #[test]
    fn uninstall_retains_or_deletes_data_according_to_preference() {
        let mut keep = HostServiceController::with_preferences(HostServicePreferences::default());
        assert_eq!(
            keep.preferences().data_retention,
            DataRetentionPolicy::KeepData
        );
        keep.apply(HostServiceEvent::Probe(facts(true, true, true)));
        let uninstalling = keep.apply(HostServiceEvent::UninstallRequested);
        assert_eq!(uninstalling.to, HostServiceState::Uninstalling);
        assert_eq!(
            uninstalling.action,
            HostServiceAction::UninstallService {
                data_policy: DataRetentionPolicy::KeepData
            }
        );
        let done = keep.apply(HostServiceEvent::UninstallCompleted {
            residual: ResidualReport::clean(),
        });
        assert_eq!(done.to, HostServiceState::Uninstalled);
        assert_eq!(done.view.notice, Some("后台服务已移除"));
        assert_eq!(done.view.status, HostUserStatus::Stopped);

        let mut delete = HostServiceController::with_preferences(HostServicePreferences {
            quit_behavior: QuitBehavior::StopOnExit,
            data_retention: DataRetentionPolicy::DeleteData,
        });
        delete.apply(HostServiceEvent::Probe(facts(true, true, true)));
        let action = delete.apply(HostServiceEvent::UninstallRequested).action;
        assert_eq!(
            action,
            HostServiceAction::UninstallService {
                data_policy: DataRetentionPolicy::DeleteData
            }
        );

        let mut failed = HostServiceController::new();
        failed.apply(HostServiceEvent::Probe(facts(true, true, true)));
        failed.apply(HostServiceEvent::UninstallRequested);
        let report = ResidualReport::from_checks(vec![ResidualCheck {
            item: ResidualItem::HelperService,
            status: ResidualStatus::Present,
            detail: "helper still loaded".into(),
        }]);
        let still = failed.apply(HostServiceEvent::UninstallCompleted { residual: report });
        assert_eq!(still.to, HostServiceState::RepairNeeded);
        assert_ne!(still.to, HostServiceState::Uninstalled);
    }

    #[test]
    fn probe_failure_and_unknown_never_report_success() {
        let mut controller = HostServiceController::new();
        controller.apply(HostServiceEvent::Probe(facts(true, true, true)));
        let failed = controller.apply(HostServiceEvent::ProbeFailed {
            detail: "launchctl print failed: permission denied".into(),
        });
        assert_eq!(failed.to, HostServiceState::RepairNeeded);
        assert_eq!(failed.view.status, HostUserStatus::Degraded);
        assert!(failed.view.message.contains("无法确认后台服务状态"));
    }

    #[test]
    fn repair_request_and_verified_clean_probe_sets_repaired_notice() {
        let mut controller = HostServiceController::new();
        controller.apply(HostServiceEvent::Probe(facts(true, true, false)));
        controller.apply(HostServiceEvent::PortOccupied { port: 8089 });
        let repairing = controller.apply(HostServiceEvent::RepairRequested);
        assert_eq!(repairing.to, HostServiceState::Recovering);
        assert_eq!(repairing.action, HostServiceAction::RepairService);
        let fixed = controller.apply(HostServiceEvent::Probe(facts(true, true, false)));
        assert_eq!(fixed.to, HostServiceState::Installed);
        assert_eq!(fixed.view.notice, Some("已修复"));
    }

    #[test]
    fn unsupported_platform_falls_back_without_start_action() {
        let mut unsupported = facts(false, false, false);
        unsupported.platform_supported = false;
        let mut controller = HostServiceController::new();
        let transition = controller.apply(HostServiceEvent::Probe(unsupported));
        assert_eq!(transition.to, HostServiceState::NotInstalled);
        assert_eq!(transition.view.status, HostUserStatus::NotReady);
        assert!(transition.view.message.contains("不支持局域网透明网关"));
        assert!(transition.view.primary.is_none());
        assert_eq!(
            transition
                .view
                .secondary
                .as_ref()
                .map(|button| button.label),
            Some("改用 HTTP 代理")
        );
        let start = controller.apply(HostServiceEvent::StartRequested);
        assert_eq!(start.to, HostServiceState::NotInstalled);
        assert_eq!(start.action, HostServiceAction::None);
    }

    #[test]
    fn user_copy_contains_no_internal_terms() {
        let mut snapshots = Vec::new();
        let states: Vec<HostServiceEvent> = vec![
            HostServiceEvent::Probe(facts(false, false, false)),
            HostServiceEvent::AuthorizationRequested,
            HostServiceEvent::AuthorizationCompleted { granted: true },
            HostServiceEvent::Probe(facts(true, true, false)),
            HostServiceEvent::StartRequested,
            HostServiceEvent::GatewayStartedVerified,
            HostServiceEvent::NetworkChanged(NetworkChange::WifiWiredSwitch),
            HostServiceEvent::StopRequested,
            HostServiceEvent::StopCompleted {
                residual: ResidualReport::from_checks(vec![ResidualCheck {
                    item: ResidualItem::PfAnchorRules,
                    status: ResidualStatus::Present,
                    detail: "pf anchor rules still loaded".into(),
                }]),
            },
            HostServiceEvent::PortOccupied { port: 8089 },
            HostServiceEvent::UninstallRequested,
            HostServiceEvent::UninstallCompleted {
                residual: ResidualReport::clean(),
            },
            HostServiceEvent::HelperCrashed,
        ];
        let mut controller = HostServiceController::new();
        for event in states {
            let transition = controller.apply(event);
            snapshots.push(transition.view);
        }
        for (index, view) in snapshots.iter().enumerate() {
            let mut fields = vec![
                view.status_label.to_string(),
                view.message.clone(),
                view.notice.unwrap_or("").to_string(),
            ];
            for button in [view.primary, view.secondary].into_iter().flatten() {
                fields.push(button.label.to_string());
            }
            let combined = fields.join(" | ").to_ascii_lowercase();
            for forbidden in [
                "launchdaemon",
                "launchd",
                "sudo",
                "terminal",
                "终端",
                "pf",
                "tun",
                "sing-box",
                "singbox",
                "doctor",
                "lease",
                "flow counters",
                "lifecycle",
                "proxybot_singbox",
                "already",
            ] {
                assert!(
                    !combined.contains(forbidden),
                    "snapshot {index} user copy contains forbidden {forbidden:?}: {combined}"
                );
            }
        }
    }

    // ---------- plan tests ----------

    #[test]
    fn plist_is_fixed_minimal_and_has_no_user_arguments() {
        let xml = render_helper_plist();
        assert!(xml.contains(&format!("<string>{HELPER_LABEL}</string>")));
        assert!(xml.contains(&format!(
            "<key>BundleProgram</key>\n    <string>{HELPER_PROGRAM_RELATIVE}</string>"
        )));
        assert!(!xml.contains("<key>MachServices</key>"));
        assert!(xml.contains("<key>RunAtLoad</key>\n    <true/>"));
        assert!(xml.contains("<key>KeepAlive</key>\n    <true/>"));
        assert!(xml.contains(&format!(
            "<key>StandardOutPath</key>\n    <string>{HELPER_LOG_PATH}</string>"
        )));
        assert!(xml.contains(&format!(
            "<key>StandardErrorPath</key>\n    <string>{HELPER_LOG_PATH}</string>"
        )));
        assert!(!xml.contains("ProgramArguments"));
        assert!(!xml.contains("MachServices"));
        assert!(!xml.contains("sudo"));
        assert!(!xml.contains("/bin/sh"));
        assert_eq!(xml, render_helper_plist());
    }

    #[test]
    fn install_upgrade_uninstall_plans_have_expected_steps_and_authorization() {
        let paths = test_paths();
        let install = plan_helper_install(&paths, &bundled());
        assert_eq!(
            install.steps,
            vec![
                ServiceStep::VerifyBundledHelper,
                ServiceStep::StopExistingGateway,
                ServiceStep::RegisterHelperService,
                ServiceStep::VerifyInstalledVersion,
            ]
        );
        assert_eq!(
            install.authorization_request.action,
            SystemAuthorizationAction::RegisterDaemon
        );
        assert_eq!(install.authorization_request.system_api, "SMAppService");
        assert_eq!(install.authorization_request.plist_name, HELPER_PLIST_NAME);
        assert!(install.authorization_request.interactive);
        assert_eq!(install.helper_program, paths.helper_program);

        let upgrade = plan_helper_upgrade(&paths, &bundled());
        assert!(upgrade.steps.contains(&ServiceStep::UpgradeHelperService));
        assert_eq!(
            upgrade.authorization_request.action,
            SystemAuthorizationAction::UpgradeDaemon
        );

        let uninstall = plan_helper_uninstall(DataRetentionPolicy::KeepData);
        assert_eq!(
            uninstall.steps,
            vec![
                ServiceStep::StopGatewayAndVerifyCleanup,
                ServiceStep::UnregisterHelperService,
                ServiceStep::VerifyServiceRemoved,
                ServiceStep::ApplyDataPolicy,
            ]
        );
        assert_eq!(
            uninstall.authorization_request.action,
            SystemAuthorizationAction::UnregisterDaemon
        );
        assert_eq!(uninstall.data_policy, DataRetentionPolicy::KeepData);
    }

    // ---------- probe tests ----------

    #[test]
    fn probe_reports_installed_running_only_from_verified_status() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let fresh = observed(&fake, &paths);
        assert!(!fresh.installed);
        assert!(fresh.residual.is_clean());
        assert_eq!(reconcile_facts(&fresh), HostServiceState::NotInstalled);

        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(false)));
        let installed = observed(&fake, &paths);
        assert!(installed.installed);
        assert!(installed.helper_reachable);
        assert_eq!(reconcile_facts(&installed), HostServiceState::Installed);

        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(true)));
        let running = observed(&fake, &paths);
        assert!(running.gateway_running);
        assert_eq!(reconcile_facts(&running), HostServiceState::Running);
    }

    #[test]
    fn probe_treats_unreachable_helper_or_version_mismatch_as_not_ready() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, None);
        let facts = observed(&fake, &paths);
        assert!(facts.installed);
        assert!(!facts.helper_reachable);
        assert_eq!(reconcile_facts(&facts), HostServiceState::RepairNeeded);

        let fake = FakeHost::healthy(&paths);
        let mut old = ok_status(false);
        old.helper_version = "0.9.0".into();
        fake.set_loaded(true, Some(old));
        let facts = observed(&fake, &paths);
        assert_eq!(reconcile_facts(&facts), HostServiceState::NeedsUpgrade);

        let fake = FakeHost::healthy(&paths);
        let mut old_runtime = ok_status(false);
        old_runtime.runtime_version = "0.4.0".into();
        fake.set_loaded(true, Some(old_runtime));
        assert_eq!(
            reconcile_facts(&observed(&fake, &paths)),
            HostServiceState::NeedsUpgrade
        );
    }

    #[test]
    fn probe_unknown_when_launchctl_fails_for_reasons_other_than_not_found() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_command(
            &launchctl_key(HELPER_LABEL),
            failed_cmd("launchctl: Operation not permitted"),
        );
        match probe_host_service(&fake, &paths, &bundled(), HostServicePorts::new(8089)) {
            ProbeOutcome::Unknown { detail } => assert!(detail.contains("launchctl")),
            other => panic!("expected unknown, got {other:?}"),
        }
    }

    #[test]
    fn probe_residual_checks_cover_pf_forwarding_routing_tun_dns_and_listeners() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_state_json(
            r#"{"tun":"utun6","previous_forwarding":"0","previous_forwarding6":"0","ipv6_routing_active":true,"pf_active":true,"pf_enable_token":"123","handoff_file":"/tmp/proxybot-gateway/handoff.json"}"#,
        );
        fake.set_command(
            "/sbin/pfctl -a com.apple/proxybot -s rules",
            ok_cmd("pass in quick on en0 inet from any to any\n"),
        );
        fake.set_command("/usr/sbin/sysctl -n net.inet.ip.forwarding", ok_cmd("1\n"));
        fake.set_command(
            "/usr/sbin/sysctl -n net.inet6.ip6.forwarding",
            ok_cmd("1\n"),
        );
        fake.set_command(
            "/sbin/route -n get default",
            ok_cmd("destination: default\ninterface: utun6\n"),
        );
        fake.set_command(
            "/sbin/ifconfig utun6",
            ok_cmd("utun6: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST>\n"),
        );
        fake.set_command(
            "/usr/sbin/lsof -nP -iUDP:53",
            ok_cmd("sing-box 123 root 7u IPv4 0x1 0t0 UDP 127.0.0.1:53\n"),
        );
        fake.set_command(
            "/usr/sbin/lsof -nP -iTCP:8089 -sTCP:LISTEN -t",
            ok_cmd("4242\n"),
        );
        fake.set_path(PF_ANCHOR_FILE, Ok(true));
        fake.set_path("/tmp/proxybot-gateway/handoff.json", Ok(true));

        let report = collect_residual_report(
            &fake,
            ResidualScope::StopGateway,
            HostServicePorts::new(8089),
        );
        assert!(!report.is_clean());
        let status = |item: ResidualItem| {
            report
                .checks
                .iter()
                .find(|check| check.item == item)
                .map(|check| check.status)
        };
        assert_eq!(
            status(ResidualItem::PfAnchorRules),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::PfAnchorFile),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::PfEnableReference),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::Ipv4Forwarding),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::Ipv6Forwarding),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::RoutingTableV4),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::TunInterface),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::DnsListener),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::Listener { port: 8089 }),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            status(ResidualItem::HandoffKey),
            Some(ResidualStatus::Present)
        );
    }

    #[test]
    fn residual_unknown_commands_make_report_not_clean() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_command(
            "/usr/sbin/sysctl -n net.inet.ip.forwarding",
            failed_cmd("sysctl: permission denied"),
        );
        let report = collect_residual_report(
            &fake,
            ResidualScope::StopGateway,
            HostServicePorts::new(8089),
        );
        assert!(!report.is_clean());
        assert_eq!(report.unknown_count(), 1);
        assert_eq!(report.present_count(), 0);
    }

    #[test]
    fn uninstall_scope_checks_helper_legacy_service_and_all_ports() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let ports = HostServicePorts::with_app_listeners(8089, 8088, 8090, Some(0));
        fake.set_command(
            &launchctl_key(HELPER_LABEL),
            ok_cmd("service = {\n\tstate = running\n}\n"),
        );
        fake.set_command(
            &launchctl_key(LEGACY_GATEWAY_LABEL),
            ok_cmd("service = {\n\tstate = running\n}\n"),
        );
        fake.set_path(LEGACY_GATEWAY_PLIST, Ok(true));
        fake.set_command(
            "/usr/sbin/lsof -nP -iTCP:8088 -sTCP:LISTEN -t",
            ok_cmd("777\n"),
        );
        let report = collect_residual_report(&fake, ResidualScope::UninstallService, ports);
        let by_item = |item: ResidualItem| {
            report
                .checks
                .iter()
                .find(|check| check.item == item)
                .map(|check| check.status)
        };
        assert_eq!(
            by_item(ResidualItem::HelperService),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            by_item(ResidualItem::GatewayService),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            by_item(ResidualItem::Listener { port: 8088 }),
            Some(ResidualStatus::Present)
        );
        assert_eq!(
            by_item(ResidualItem::Listener { port: 8089 }),
            Some(ResidualStatus::Clean)
        );
        assert_eq!(
            by_item(ResidualItem::Listener { port: 8090 }),
            Some(ResidualStatus::Clean)
        );
    }

    // ---------- executor tests ----------

    #[test]
    fn install_with_blocked_authorization_does_not_claim_installed() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let executor = HostServiceExecutor::new(&fake);
        let outcome = executor.install(&paths, &bundled(), HostServicePorts::new(8089));
        match outcome {
            ServiceOperationOutcome::Blocked { detail } => {
                assert!(detail.starts_with("BLOCKED:"));
                assert!(detail.contains("SMAppService"));
                assert!(detail.contains("no sudo/terminal fallback"));
            }
            other => panic!("expected blocked, got {other:?}"),
        }
        assert_eq!(fake.auth_call_count(), 1);
        assert!(!observed(&fake, &paths).installed);
    }

    #[test]
    fn install_with_authorized_registration_verifies_installed_state() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths)
            .with_authorization(AuthorizationOutcome::Authorized, Some(ok_status(false)));
        let executor = HostServiceExecutor::new(&fake);
        let outcome = executor.install(&paths, &bundled(), HostServicePorts::new(8089));
        match outcome {
            ServiceOperationOutcome::Completed { state, facts } => {
                assert_eq!(state, HostServiceState::Installed);
                assert!(facts.installed);
                assert!(facts.helper_reachable);
            }
            other => panic!("expected completed installed, got {other:?}"),
        }
    }

    #[test]
    fn install_requires_verification_even_after_authorized_result() {
        let paths = test_paths();
        // Authorized, but the probe still sees a stale/unreachable helper.
        let fake = FakeHost::healthy(&paths).with_authorization(
            AuthorizationOutcome::Authorized,
            Some(HelperServiceStatus {
                protocol_version: HELPER_PROTOCOL_VERSION,
                helper_version: "0.1.0".into(),
                runtime_version: "0.5.0".into(),
                gateway_running: false,
                helper_instance_id: None,
            }),
        );
        let executor = HostServiceExecutor::new(&fake);
        let outcome = executor.install(&paths, &bundled(), HostServicePorts::new(8089));
        match outcome {
            ServiceOperationOutcome::Failed { step, detail, .. } => {
                assert_eq!(step, "verify-install");
                assert!(detail.contains("not confirmed"));
            }
            other => panic!("expected failed verification, got {other:?}"),
        }
    }

    #[test]
    fn install_already_current_is_idempotent_without_authorization() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(false)));
        let executor = HostServiceExecutor::new(&fake);
        let outcome = executor.install(&paths, &bundled(), HostServicePorts::new(8089));
        match outcome {
            ServiceOperationOutcome::Completed { state, .. } => {
                assert_eq!(state, HostServiceState::Installed)
            }
            other => panic!("expected completed, got {other:?}"),
        }
        assert_eq!(fake.auth_call_count(), 0);
    }

    #[test]
    fn install_denied_or_interaction_required_is_not_success() {
        let paths = test_paths();
        let denied =
            FakeHost::healthy(&paths).with_authorization(AuthorizationOutcome::Denied, None);
        let outcome = HostServiceExecutor::new(&denied).install(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        assert_eq!(outcome, ServiceOperationOutcome::AuthorizationDenied);

        let needs_prompt = FakeHost::healthy(&paths)
            .with_authorization(AuthorizationOutcome::UserInteractionRequired, None);
        let outcome = HostServiceExecutor::new(&needs_prompt).install(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        assert!(matches!(
            outcome,
            ServiceOperationOutcome::NeedsAuthorization { .. }
        ));
    }

    #[test]
    fn install_missing_bundled_helper_fails_before_authorization() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_path(&paths.helper_program.display().to_string(), Ok(false));
        let outcome = HostServiceExecutor::new(&fake).install(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Failed { step, .. } => {
                assert_eq!(step, "verify-bundled-helper")
            }
            other => panic!("expected failed, got {other:?}"),
        }
        assert_eq!(fake.auth_call_count(), 0);
    }

    #[test]
    fn upgrade_blocked_then_authorized_and_verified() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let mut old = ok_status(false);
        old.helper_version = "0.9.0".into();
        fake.set_loaded(true, Some(old));
        let outcome = HostServiceExecutor::new(&fake).upgrade(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        assert!(matches!(outcome, ServiceOperationOutcome::Blocked { .. }));

        let fake = FakeHost::healthy(&paths);
        let mut old = ok_status(false);
        old.helper_version = "0.9.0".into();
        fake.set_loaded(true, Some(old));
        fake.set_authorization(AuthorizationOutcome::Authorized);
        *fake.authorized_helper.borrow_mut() = Some(ok_status(false));
        let outcome = HostServiceExecutor::new(&fake).upgrade(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Completed { state, facts } => {
                assert_eq!(state, HostServiceState::Installed);
                assert!(facts.versions_match());
            }
            other => panic!("expected completed upgrade, got {other:?}"),
        }
    }

    #[test]
    fn upgrade_already_current_is_noop() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(false)));
        let outcome = HostServiceExecutor::new(&fake).upgrade(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Completed { state, .. } => {
                assert_eq!(state, HostServiceState::Installed)
            }
            other => panic!("expected completed, got {other:?}"),
        }
        assert_eq!(fake.auth_call_count(), 0);
    }

    #[test]
    fn stop_is_idempotent_and_verifies_cleanup() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(true)));
        fake.set_stop(Ok(GatewayStopReport::Stopped));
        let executor = HostServiceExecutor::new(&fake);
        let first = executor.stop_idempotent(&paths, &bundled(), HostServicePorts::new(8089));
        match first {
            ServiceOperationOutcome::Completed { state, facts } => {
                assert_eq!(state, HostServiceState::Installed);
                assert!(!facts.gateway_running);
            }
            other => panic!("expected completed stop, got {other:?}"),
        }
        assert_eq!(fake.stop_calls.get(), 1);

        fake.set_stop(Ok(GatewayStopReport::AlreadyStopped));
        let second = executor.stop_idempotent(&paths, &bundled(), HostServicePorts::new(8089));
        match second {
            ServiceOperationOutcome::Completed { state, .. } => {
                assert_eq!(state, HostServiceState::Installed)
            }
            other => panic!("expected idempotent completed stop, got {other:?}"),
        }
        assert_eq!(fake.stop_calls.get(), 2);
    }

    #[test]
    fn stop_on_fresh_host_is_noop_even_when_unprivileged_pf_reads_fail() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        for anchor in PF_ANCHORS {
            fake.set_command(
                &format!("/sbin/pfctl -a {anchor} -s rules"),
                failed_cmd("pfctl: /dev/pf: Permission denied"),
            );
        }
        fake.set_command(
            "/usr/sbin/sysctl -n net.inet.ip.forwarding",
            failed_cmd("sysctl: permission denied"),
        );
        let outcome = HostServiceExecutor::new(&fake).stop_idempotent(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Completed { state, .. } => {
                assert_eq!(state, HostServiceState::NotInstalled)
            }
            other => panic!("expected fresh no-op stop, got {other:?}"),
        }
    }

    #[test]
    fn stop_reports_failure_when_stop_fails_or_residual_remains() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(true)));
        fake.set_stop(Err("stop gateway: permission denied".into()));
        let outcome = HostServiceExecutor::new(&fake).stop_idempotent(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Failed { step, detail, .. } => {
                assert_eq!(step, "stop-gateway");
                assert!(detail.contains("permission denied"));
            }
            other => panic!("expected failed stop, got {other:?}"),
        }

        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(true)));
        fake.set_stop(Ok(GatewayStopReport::Stopped));
        fake.set_state_json(r#"{"previous_forwarding":"0","pf_active":false}"#);
        fake.set_command("/usr/sbin/sysctl -n net.inet.ip.forwarding", ok_cmd("1\n"));
        let outcome = HostServiceExecutor::new(&fake).stop_idempotent(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Failed { step, residual, .. } => {
                assert_eq!(step, "cleanup-network");
                assert!(!residual.is_clean());
                assert!(residual.present_count() >= 1);
            }
            other => panic!("expected failed cleanup, got {other:?}"),
        }
    }

    #[test]
    fn stop_reports_failure_when_gateway_still_reports_running() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(true)));
        fake.set_stop(Ok(GatewayStopReport::Stopped));
        fake.stop_updates_gateway.set(false);
        let outcome = HostServiceExecutor::new(&fake).stop_idempotent(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Failed { step, detail, .. } => {
                assert_eq!(step, "verify-stop");
                assert!(detail.contains("still reports running"));
            }
            other => panic!("expected failed verify, got {other:?}"),
        }
    }

    #[test]
    fn uninstall_stops_unregisters_verifies_and_applies_data_policy() {
        let paths = test_paths();
        let temp_dir =
            std::env::temp_dir().join(format!("proxybot-host-service-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");

        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(true)));
        fake.set_stop(Ok(GatewayStopReport::Stopped));
        fake.set_authorization(AuthorizationOutcome::Authorized);
        let executor = HostServiceExecutor::new(&fake);
        let outcome = executor.uninstall(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
            &temp_dir,
            DataRetentionPolicy::KeepData,
        );
        match outcome.service {
            ServiceOperationOutcome::Completed { state, facts } => {
                assert_eq!(state, HostServiceState::Uninstalled);
                assert!(!facts.installed);
            }
            other => panic!("expected completed uninstall, got {other:?}"),
        }
        assert!(outcome.data.applied);
        assert!(outcome.data.removed.is_empty());
        assert_eq!(outcome.data.retained, DataCategory::ALL.to_vec());
        assert!(fake.removed.borrow().is_empty());
        assert!(fake.texts.borrow().get(GATEWAY_STATE_FILE).is_some());
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn uninstall_blocked_does_not_delete_data_or_claim_removed() {
        let paths = test_paths();
        let temp_dir = std::env::temp_dir().join(format!(
            "proxybot-host-service-test-blocked-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");

        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(false)));
        fake.set_authorization(AuthorizationOutcome::Unavailable {
            detail: BLOCKED_SYSTEM_AUTHORIZATION.to_string(),
        });
        let outcome = HostServiceExecutor::new(&fake).uninstall(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
            &temp_dir,
            DataRetentionPolicy::DeleteData,
        );
        assert!(matches!(
            outcome.service,
            ServiceOperationOutcome::Blocked { .. }
        ));
        assert!(!outcome.data.applied);
        assert!(fake.removed.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn uninstall_verify_failure_keeps_service_uninstalled_false_and_data_untouched() {
        let paths = test_paths();
        let temp_dir = std::env::temp_dir().join(format!(
            "proxybot-host-service-test-residual-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");

        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(false)));
        fake.set_authorization(AuthorizationOutcome::Authorized);
        // The authorized unregister effect leaves launchctl unreadable so the
        // post-unregister verification cannot confirm removal.
        *fake.unregister_command.borrow_mut() =
            Some(failed_cmd("launchctl: Operation not permitted"));
        let outcome = HostServiceExecutor::new(&fake).uninstall(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
            &temp_dir,
            DataRetentionPolicy::DeleteData,
        );
        match outcome.service {
            ServiceOperationOutcome::Failed { step, .. } => assert_eq!(step, "verify-uninstall"),
            other => panic!("expected verify failure, got {other:?}"),
        }
        assert!(!outcome.data.applied);
        assert!(fake.removed.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn delete_data_policy_removes_only_fixed_profile_items() {
        let paths = test_paths();
        let temp_dir = std::env::temp_dir().join(format!(
            "proxybot-host-service-test-data-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");
        let fake = FakeHost::healthy(&paths);
        let executor = HostServiceExecutor::new(&fake);
        let disposition = executor.apply_data_policy(&temp_dir, DataRetentionPolicy::DeleteData);
        assert!(disposition.applied);
        assert_eq!(disposition.removed, DataCategory::ALL.to_vec());
        assert!(disposition.failed.is_empty());
        let removed = fake.removed.borrow().clone();
        assert_eq!(removed.len(), data_items(&temp_dir).len());
        for path in &removed {
            assert!(
                path.starts_with(&temp_dir),
                "removed path escapes profile dir: {}",
                path.display()
            );
        }
        assert!(removed.iter().any(|path| path.ends_with("history.sqlite")));
        assert!(removed.iter().any(|path| path.ends_with("ca.pem")));
        assert!(removed.iter().any(|path| path.ends_with("rules")));
        assert!(removed.iter().any(|path| path.ends_with("gateway.json")));
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn keep_data_policy_is_default_and_deletes_nothing() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let executor = HostServiceExecutor::new(&fake);
        let disposition = executor.apply_data_policy(
            Path::new("/tmp/proxybot-no-delete"),
            DataRetentionPolicy::KeepData,
        );
        assert!(disposition.applied);
        assert!(disposition.removed.is_empty());
        assert_eq!(disposition.retained, DataCategory::ALL.to_vec());
        assert!(fake.removed.borrow().is_empty());
    }

    #[test]
    fn non_macos_probe_reports_unsupported_without_commands() {
        let paths = test_paths();
        let mut fake = FakeHost::healthy(&paths);
        fake.macos = false;
        let outcome = probe_host_service(&fake, &paths, &bundled(), HostServicePorts::new(8089));
        match outcome {
            ProbeOutcome::Observed(facts) => {
                assert!(!facts.platform_supported);
                assert!(!facts.installed);
                assert_eq!(reconcile_facts(&facts), HostServiceState::NotInstalled);
            }
            other => panic!("expected observed unsupported, got {other:?}"),
        }
        assert!(fake.command_calls().is_empty());
    }

    // ---------- registration / pairing / rollback / recovery tests ----------

    #[test]
    fn registration_requires_approval_and_unknown_are_distinguished_from_not_installed() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        *fake.registration.borrow_mut() = ServiceRegistration::RequiresApproval;
        let report = match probe_host_service_detailed(
            &fake,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        ) {
            DetailedProbeOutcome::Observed(report) => report,
            other => panic!("expected observed, got {other:?}"),
        };
        assert!(report.facts.installed);
        assert_eq!(
            reconcile_facts_with_registration(&report.facts, &report.registration),
            HostServiceState::NeedsAuthorization
        );
        let mut controller = HostServiceController::new();
        let transition = controller.apply_detailed_probe(DetailedProbeOutcome::Observed(report));
        assert_eq!(transition.to, HostServiceState::NeedsAuthorization);
        assert_eq!(
            transition.view.primary.as_ref().map(|button| button.label),
            Some("授权后台服务")
        );

        let fake = FakeHost::healthy(&paths);
        *fake.registration.borrow_mut() =
            ServiceRegistration::Unknown("status query failed".into());
        let report = match probe_host_service_detailed(
            &fake,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        ) {
            DetailedProbeOutcome::Observed(report) => report,
            other => panic!("expected observed, got {other:?}"),
        };
        assert_eq!(
            reconcile_facts_with_registration(&report.facts, &report.registration),
            HostServiceState::RepairNeeded
        );
        let mut controller = HostServiceController::new();
        let transition = controller.apply_detailed_probe(DetailedProbeOutcome::Observed(report));
        assert_eq!(transition.to, HostServiceState::RepairNeeded);
        assert!(transition.view.message.contains("无法确认后台服务状态"));
    }

    #[test]
    fn probe_version_mismatch_identity_maps_to_needs_upgrade_without_fake_success() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let mut old = ok_status(false);
        old.helper_version = "0.9.0".into();
        fake.set_loaded(true, Some(old.clone()));
        *fake.helper_probe_error.borrow_mut() = Some(HelperProbeError {
            code: "helper_version_mismatch".into(),
            detail: "helper reported helper_version_mismatch".into(),
            status: Some(old),
        });
        let report = match probe_host_service_detailed(
            &fake,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        ) {
            DetailedProbeOutcome::Observed(report) => report,
            other => panic!("expected observed, got {other:?}"),
        };
        assert!(report.facts.helper_reachable);
        assert_eq!(
            report.facts.installed_helper_version.as_deref(),
            Some("0.9.0")
        );
        assert_eq!(
            reconcile_facts_with_registration(&report.facts, &report.registration),
            HostServiceState::NeedsUpgrade
        );

        let outcome = HostServiceExecutor::new(&fake).install(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        assert!(
            !matches!(outcome, ServiceOperationOutcome::Completed { .. }),
            "version-mismatched helper must never be reported as installed/current"
        );
    }

    #[test]
    fn pairing_key_is_created_once_private_and_reloads() {
        let temp_dir = std::env::temp_dir().join(format!(
            "proxybot-helper-pairing-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");
        let first = load_or_create_helper_secret(&temp_dir).expect("create secret");
        let second = load_or_create_helper_secret(&temp_dir).expect("reload secret");
        assert_eq!(first, second);
        let path = helper_key_path(&temp_dir);
        assert_eq!(
            std::fs::read(&path).expect("key bytes"),
            first.to_raw_bytes()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
                .expect("loosen for test");
            assert!(load_helper_secret(&temp_dir).is_err());
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .expect("restore");
        }
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[cfg(unix)]
    #[test]
    fn helper_pairing_key_loader_fails_closed_on_symlink_permissions_owner_size_and_content() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};

        let temp_dir = std::env::temp_dir().join(format!(
            "proxybot-helper-key-hardening-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");
        let path = helper_key_path(&temp_dir);
        let secret = load_or_create_helper_secret(&temp_dir).expect("create secret");
        let owner = std::fs::metadata(&path).expect("metadata").uid();
        assert_eq!(
            load_helper_secret_for_owner(&temp_dir, owner).expect("valid key"),
            secret
        );

        // Wrong owner (e.g. a key copied from another account) is rejected.
        assert!(
            load_helper_secret_for_owner(&temp_dir, owner.wrapping_add(1)).is_err(),
            "key owned by another uid must be rejected"
        );

        // Broad, read-only and special-looking permission modes are rejected;
        // only exact 0600 is accepted.
        for mode in [0o644, 0o660, 0o700, 0o400, 0o602] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                .expect("set mode");
            assert!(
                load_helper_secret_for_owner(&temp_dir, owner).is_err(),
                "mode {mode:o} must be rejected"
            );
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .expect("restore mode");

        // Wrong sizes and all-zero content fail validation.
        for bytes in [vec![9u8; 31], vec![9u8; 33], vec![0u8; 32]] {
            std::fs::remove_file(&path).expect("remove key");
            std::fs::write(&path, &bytes).expect("write key");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode");
            assert!(
                load_helper_secret_for_owner(&temp_dir, owner).is_err(),
                "invalid key bytes ({len} bytes) must be rejected",
                len = bytes.len()
            );
        }
        std::fs::remove_file(&path).expect("remove key");
        std::fs::write(&path, secret.to_raw_bytes()).expect("restore key");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .expect("restore mode");
        assert_eq!(
            load_helper_secret_for_owner(&temp_dir, owner).expect("restored key"),
            secret
        );

        // A symlink at the key path is rejected even when it targets a valid
        // 0600 key.
        let target = temp_dir.join("real-helper.key");
        std::fs::write(&target, secret.to_raw_bytes()).expect("write target");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))
            .expect("target mode");
        std::fs::remove_file(&path).expect("remove key");
        symlink(&target, &path).expect("symlink key path");
        assert!(
            load_helper_secret_for_owner(&temp_dir, owner).is_err(),
            "symlink key path must be rejected"
        );
        std::fs::remove_file(&path).expect("remove symlink");

        // A directory or missing file at the key path is rejected.
        std::fs::create_dir(&path).expect("directory at key path");
        assert!(load_helper_secret_for_owner(&temp_dir, owner).is_err());
        std::fs::remove_dir(&path).expect("remove directory");
        assert!(load_helper_secret_for_owner(&temp_dir, owner).is_err());
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[cfg(unix)]
    #[test]
    fn helper_pairing_key_is_validated_and_read_from_the_same_open_descriptor() {
        use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};

        let temp_dir = std::env::temp_dir().join(format!(
            "proxybot-helper-key-toctou-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");
        let path = helper_key_path(&temp_dir);
        let old_secret = HelperSecret::from_slice(&[0x21; 32]).unwrap();
        let new_secret = HelperSecret::from_slice(&[0x22; 32]).unwrap();
        std::fs::write(&path, old_secret.to_raw_bytes()).expect("write old key");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("old mode");
        let owner = std::fs::metadata(&path).expect("metadata").uid();

        // Open the old key exactly like the production loader does.
        let mut options = std::fs::OpenOptions::new();
        options
            .read(true)
            .custom_flags(HELPER_KEY_O_NOFOLLOW | HELPER_KEY_O_CLOEXEC | HELPER_KEY_O_NONBLOCK);
        let opened = options.open(&path).expect("open old key");

        // Swap the path for a different valid key after the open. The already
        // opened descriptor must still validate and read the old key, proving
        // there is no second path lookup between metadata check and content.
        std::fs::remove_file(&path).expect("remove old key path");
        std::fs::write(&path, new_secret.to_raw_bytes()).expect("write new key");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("new mode");
        let from_open_descriptor =
            read_helper_secret_from_open_file(opened, owner).expect("read validated fd");
        assert_eq!(from_open_descriptor, old_secret);
        let from_path = load_helper_secret_for_owner(&temp_dir, owner).expect("read new key");
        assert_eq!(from_path, new_secret);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[cfg(unix)]
    #[test]
    fn helper_pairing_key_errors_never_contain_key_material() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

        let temp_dir = std::env::temp_dir().join(format!(
            "proxybot-helper-key-redaction-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");
        let path = helper_key_path(&temp_dir);
        let key_bytes = *b"0123456789abcdef0123456789abcdef";
        let key_text = std::str::from_utf8(&key_bytes).expect("ascii key");
        std::fs::write(&path, key_bytes).expect("write key");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode");
        let owner = std::fs::metadata(&path).expect("metadata").uid();
        let mut errors = Vec::new();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("loosen");
        errors.push(load_helper_secret_for_owner(&temp_dir, owner).unwrap_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("restore");
        errors.push(load_helper_secret_for_owner(&temp_dir, owner.wrapping_add(1)).unwrap_err());
        std::fs::remove_file(&path).expect("remove key");
        errors.push(load_helper_secret_for_owner(&temp_dir, owner).unwrap_err());
        for error in &errors {
            assert!(
                error.contains("helper pairing key"),
                "unexpected error: {error}"
            );
            assert!(!error.contains(key_text), "error must not contain the key");
            assert!(
                !error.contains("0123456789abcdef"),
                "error must not contain key fragments"
            );
        }
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn upgrade_denied_keeps_old_helper_registered_and_usable() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let mut old = ok_status(false);
        old.helper_version = "0.9.0".into();
        fake.set_loaded(true, Some(old));
        fake.set_authorization(AuthorizationOutcome::Denied);
        *fake.authorized_helper.borrow_mut() = Some(ok_status(false));
        let outcome = HostServiceExecutor::new(&fake).upgrade(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        assert_eq!(outcome, ServiceOperationOutcome::AuthorizationDenied);
        assert_eq!(fake.auth_call_count(), 1);
        assert_eq!(*fake.registration.borrow(), ServiceRegistration::Enabled);
        let report = match probe_host_service_detailed(
            &fake,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        ) {
            DetailedProbeOutcome::Observed(report) => report,
            other => panic!("expected observed, got {other:?}"),
        };
        assert!(report.facts.helper_reachable);
        assert_eq!(
            report.facts.installed_helper_version.as_deref(),
            Some("0.9.0")
        );
        assert_eq!(
            reconcile_facts_with_registration(&report.facts, &report.registration),
            HostServiceState::NeedsUpgrade
        );
    }

    #[test]
    fn upgrade_verification_failure_keeps_old_helper_and_reports_failure() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        let mut old = ok_status(false);
        old.helper_version = "0.9.0".into();
        fake.set_loaded(true, Some(old.clone()));
        fake.set_authorization(AuthorizationOutcome::Authorized);
        // The system registration call "succeeds" but the old helper is still
        // the one answering (upgrade not actually applied).
        *fake.authorized_helper.borrow_mut() = Some(old);
        let outcome = HostServiceExecutor::new(&fake).upgrade(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Failed { step, detail, .. } => {
                assert_eq!(step, "verify-upgrade");
                assert!(detail.contains("not confirmed"));
            }
            other => panic!("expected failed verification, got {other:?}"),
        }
        assert_eq!(*fake.registration.borrow(), ServiceRegistration::Enabled);
        let report = match probe_host_service_detailed(
            &fake,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        ) {
            DetailedProbeOutcome::Observed(report) => report,
            other => panic!("expected observed, got {other:?}"),
        };
        assert!(report.facts.helper_reachable);
        assert_eq!(
            report.facts.installed_helper_version.as_deref(),
            Some("0.9.0")
        );
        assert_eq!(
            reconcile_facts_with_registration(&report.facts, &report.registration),
            HostServiceState::NeedsUpgrade
        );
    }

    #[test]
    fn helper_crash_recovery_requires_verified_helper() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, None);
        let outcome = HostServiceExecutor::new(&fake).recover(
            RecoveryTrigger::HelperCrashed,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            RecoveryOutcome::Failed { step, .. } => assert_eq!(step, "helper-restart"),
            other => panic!("expected failed helper restart, got {other:?}"),
        }

        fake.set_loaded(true, Some(ok_status(true)));
        let outcome = HostServiceExecutor::new(&fake).recover(
            RecoveryTrigger::HelperCrashed,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            RecoveryOutcome::Recovered {
                gateway_running, ..
            } => assert!(gateway_running),
            other => panic!("expected recovered after restart, got {other:?}"),
        }
    }

    #[test]
    fn wake_and_lan_ip_change_recovery_keeps_running_gateway_honest() {
        let paths = test_paths();
        for trigger in [
            RecoveryTrigger::SystemWake,
            RecoveryTrigger::NetworkChanged(NetworkChange::WifiWiredSwitch),
            RecoveryTrigger::NetworkChanged(NetworkChange::LanIpChanged),
        ] {
            let fake = FakeHost::healthy(&paths);
            fake.set_loaded(true, Some(ok_status(true)));
            let outcome = HostServiceExecutor::new(&fake).recover(
                trigger,
                &paths,
                &bundled(),
                HostServicePorts::new(8089),
            );
            match outcome {
                RecoveryOutcome::Recovered {
                    gateway_running,
                    residual,
                    ..
                } => {
                    assert!(gateway_running);
                    assert!(residual.is_clean());
                }
                other => panic!("expected recovered running, got {other:?}"),
            }

            let fake = FakeHost::healthy(&paths);
            fake.set_loaded(true, Some(ok_status(false)));
            let outcome = HostServiceExecutor::new(&fake).recover(
                trigger,
                &paths,
                &bundled(),
                HostServicePorts::new(8089),
            );
            match outcome {
                RecoveryOutcome::Recovered {
                    gateway_running, ..
                } => assert!(!gateway_running),
                other => panic!("expected recovered stopped, got {other:?}"),
            }
        }
    }

    #[test]
    fn unclean_shutdown_recovery_cleans_or_reports_failure() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(false)));
        let outcome = HostServiceExecutor::new(&fake).recover(
            RecoveryTrigger::UncleanShutdown,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        assert!(matches!(
            outcome,
            RecoveryOutcome::Recovered {
                gateway_running: false,
                ..
            }
        ));

        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(false)));
        fake.set_state_json(r#"{"previous_forwarding":"0","pf_active":false}"#);
        fake.set_command("/usr/sbin/sysctl -n net.inet.ip.forwarding", ok_cmd("1\n"));
        let outcome = HostServiceExecutor::new(&fake).recover(
            RecoveryTrigger::UncleanShutdown,
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            RecoveryOutcome::Failed { step, residual, .. } => {
                assert_eq!(step, "cleanup-network");
                assert!(!residual.is_clean());
            }
            other => panic!("expected failed cleanup, got {other:?}"),
        }
    }

    #[test]
    fn privileged_helper_stop_trusts_root_verified_cleanup_only_without_residue() {
        let paths = test_paths();
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(true)));
        fake.set_stop(Ok(GatewayStopReport::Stopped));
        fake.privileged_cleanup.set(true);
        for anchor in PF_ANCHORS {
            fake.set_command(
                &format!("/sbin/pfctl -a {anchor} -s rules"),
                failed_cmd("pfctl: /dev/pf: Permission denied"),
            );
        }
        fake.set_command(
            "/usr/sbin/sysctl -n net.inet.ip.forwarding",
            failed_cmd("sysctl: permission denied"),
        );
        let outcome = HostServiceExecutor::new(&fake).stop_idempotent(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        match outcome {
            ServiceOperationOutcome::Completed { state, facts } => {
                assert_eq!(state, HostServiceState::Installed);
                assert!(facts.residual.is_clean());
            }
            other => panic!("expected helper-verified clean stop, got {other:?}"),
        }

        // Definite residue (not merely an unreadable pfctl) still fails even
        // when the helper claims privileged cleanup.
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(true)));
        fake.set_stop(Ok(GatewayStopReport::Stopped));
        fake.privileged_cleanup.set(true);
        fake.set_state_json(r#"{"previous_forwarding":"0","pf_active":false}"#);
        fake.set_command("/usr/sbin/sysctl -n net.inet.ip.forwarding", ok_cmd("1\n"));
        let outcome = HostServiceExecutor::new(&fake).stop_idempotent(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
        );
        assert!(matches!(
            outcome,
            ServiceOperationOutcome::Failed {
                step: "cleanup-network",
                ..
            }
        ));
    }

    #[test]
    fn uninstall_registration_verification_failure_does_not_delete_data() {
        let paths = test_paths();
        let temp_dir = std::env::temp_dir().join(format!(
            "proxybot-host-service-test-reg-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("temp dir");
        let fake = FakeHost::healthy(&paths);
        fake.set_loaded(true, Some(ok_status(false)));
        fake.set_authorization(AuthorizationOutcome::Authorized);
        *fake.unregister_registration.borrow_mut() = Some(ServiceRegistration::Enabled);
        let outcome = HostServiceExecutor::new(&fake).uninstall(
            &paths,
            &bundled(),
            HostServicePorts::new(8089),
            &temp_dir,
            DataRetentionPolicy::DeleteData,
        );
        match outcome.service {
            ServiceOperationOutcome::Failed { step, .. } => assert_eq!(step, "verify-uninstall"),
            other => panic!("expected verify failure, got {other:?}"),
        }
        assert!(!outcome.data.applied);
        assert!(fake.removed.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn requires_approval_unregister_skips_helper_state_cleanup_and_succeeds() {
        let result = authorize_daemon_unregister(
            ServiceRegistration::RequiresApproval,
            || panic!("cleanup must not be invoked for a never-approved daemon"),
            || Ok(()),
        );
        assert_eq!(result, AuthorizationOutcome::Authorized);
    }

    #[test]
    fn enabled_unregister_fails_closed_when_helper_state_cleanup_is_unreachable() {
        let result = authorize_daemon_unregister(
            ServiceRegistration::Enabled,
            || Err("helper is unreachable".into()),
            || panic!("SMAppService unregister must not run after cleanup failure"),
        );
        match result {
            AuthorizationOutcome::Failed { detail } => {
                assert!(detail.contains("uninstall-state cleanup failed"));
            }
            other => panic!("expected fail-closed cleanup result, got {other:?}"),
        }
    }

    #[test]
    fn enabled_unregister_cleans_root_state_before_daemon_unregister() {
        let order = std::cell::RefCell::new(Vec::new());
        let result = authorize_daemon_unregister(
            ServiceRegistration::Enabled,
            || {
                order.borrow_mut().push("cleanup");
                Ok(())
            },
            || {
                order.borrow_mut().push("unregister");
                Ok(())
            },
        );
        assert_eq!(result, AuthorizationOutcome::Authorized);
        assert_eq!(*order.borrow(), vec!["cleanup", "unregister"]);
    }

    #[test]
    fn new_client_authenticates_legacy_four_field_helper_and_reports_upgrade_not_protocol_damage() {
        use std::io::{Read as _, Write as _};
        use std::os::unix::net::UnixListener;
        use std::time::Duration;

        let dir = std::path::PathBuf::from("/tmp").join(format!(
            "pb-lh-{}-{}",
            std::process::id(),
            current_unix_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("h.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let secret = HelperSecret::from_slice(&[44u8; 32]).unwrap();
        let secret_for_server = secret.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0u8; 1024];
            loop {
                let count = stream.read(&mut buffer).unwrap();
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
                if bytes.contains(&b'\n') {
                    break;
                }
            }
            let text = std::str::from_utf8(&bytes).unwrap().trim();
            let envelope = HelperEnvelope::decode_json(text).unwrap();
            let old_status = HelperServiceStatus {
                protocol_version: 1,
                helper_version: "0.9.0".into(),
                runtime_version: "0.5.0".into(),
                gateway_running: false,
                helper_instance_id: None,
            };
            let error =
                proxybot_engine::gateway::helper_service::HelperError::UnsupportedProtocol {
                    expected: 1,
                    got: HELPER_PROTOCOL_VERSION,
                };
            let response = HelperWireResponse::failure(
                Some(&envelope.request.request_id),
                &error,
                Some(&old_status),
                &secret_for_server,
            )
            .unwrap();
            let json = response.encode_json().unwrap();
            stream.write_all(json.as_bytes()).unwrap();
            stream.write_all(b"\n").unwrap();
        });
        let versions = HelperClientVersions::new("1.0.0", "0.5.0", "0.0.2");
        let failure = helper_ipc_call_at(
            &socket,
            &secret,
            HelperOperation::QueryStatus,
            &versions,
            1_000_000,
        )
        .expect_err("old helper must report an upgrade gate");
        server.join().unwrap();
        assert_eq!(
            failure.code, "helper_protocol_mismatch",
            "new client must authenticate legacy 4-field response and surface protocol upgrade gate"
        );
        assert!(failure.is_version_mismatch());
        let old = failure.status.expect("old helper identity snapshot");
        assert_eq!(old.helper_version, "0.9.0");
        assert_eq!(old.helper_instance_id, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_semantic_version_old_protocol_helper_is_needs_upgrade_not_compatible() {
        let mut old = facts(true, true, false);
        old.installed_protocol_version = Some(HELPER_PROTOCOL_VERSION - 1);
        old.installed_helper_version = Some(old.bundled_helper_version.clone());
        old.installed_runtime_version = Some(old.bundled_runtime_version.clone());
        assert!(
            !old.versions_match(),
            "same semantic helper/runtime versions with old protocol must not be treated as compatible"
        );
        let mut controller = HostServiceController::new();
        let transition = controller.apply(HostServiceEvent::Probe(old));
        assert_eq!(transition.to, HostServiceState::NeedsUpgrade);
        assert_eq!(
            transition.view.primary.as_ref().map(|button| button.label),
            Some("更新后台服务")
        );
    }
}
