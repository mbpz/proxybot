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
    GatewayCleanupFacts, HELPER_PROTOCOL_VERSION, HelperServiceStatus,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkChange {
    WifiWiredSwitch,
    LanIpChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostServiceEvent {
    /// Authoritative probe result.
    Probe(ServiceFacts),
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
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>BundleProgram</key>
    <string>{program}</string>
    <key>MachServices</key>
    <dict>
        <key>{label}</key>
        <true/>
    </dict>
    <key>RunAtLoad</key>
    <false/>
    <key>KeepAlive</key>
    <false/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#
    )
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
}

/// Narrow host boundary. All system effects are injected through this trait so
/// tests can script command output and never touch the real Mac.
pub trait HostSystem {
    fn is_macos(&self) -> bool;
    fn run_command(&self, spec: &CommandSpec) -> Result<CommandOutput, String>;
    fn read_text(&self, path: &Path) -> Result<Option<String>, String>;
    fn path_exists(&self, path: &Path) -> Result<bool, String>;
    fn helper_status(&self) -> Result<HelperServiceStatus, String>;
    fn request_system_authorization(
        &self,
        action: SystemAuthorizationAction,
    ) -> AuthorizationOutcome;
    fn stop_gateway(&self) -> Result<GatewayStopReport, String>;
    fn remove_path(&self, path: &Path) -> Result<(), String>;
}

/// Real host. It never runs `sudo`, a terminal, or an arbitrary privileged
/// shell. Probes use allowlisted read-only/system commands; system
/// authorization/helper IPC honestly return `BLOCKED` until the macOS bridge
/// is implemented.
pub struct RealHostSystem;

impl RealHostSystem {
    pub fn new() -> Self {
        Self
    }
}

impl Default for RealHostSystem {
    fn default() -> Self {
        Self::new()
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
        Err(BLOCKED_HELPER_IPC.to_string())
    }

    fn request_system_authorization(
        &self,
        action: SystemAuthorizationAction,
    ) -> AuthorizationOutcome {
        AuthorizationOutcome::Unavailable {
            detail: format!(
                "{BLOCKED_SYSTEM_AUTHORIZATION} (action={})",
                action.internal_name()
            ),
        }
    }

    fn stop_gateway(&self) -> Result<GatewayStopReport, String> {
        #[cfg(target_os = "macos")]
        {
            use proxybot_engine::gateway::run::{GatewayStopOutcome, stop};
            match stop() {
                Ok(GatewayStopOutcome::NotRunning) => Ok(GatewayStopReport::NotRunning),
                Ok(GatewayStopOutcome::AlreadyStopped) => Ok(GatewayStopReport::AlreadyStopped),
                Ok(GatewayStopOutcome::Stopped { .. }) => Ok(GatewayStopReport::Stopped),
                Err(error) => Err(format!("{error:#}")),
            }
        }
        #[cfg(not(target_os = "macos"))]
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

/// Probe installation/runtime facts using the injected host.
///
/// A missing launchctl job is `installed = false`. A launchctl failure that is
/// not a definite "not found" is `Unknown`. The helper status query failing
/// means `helper_reachable = false` (never "assume current"); residual checks
/// run only when the gateway is not reported running.
pub fn probe_host_service(
    host: &dyn HostSystem,
    _paths: &HelperPaths,
    bundled: &BundledVersions,
    ports: HostServicePorts,
) -> ProbeOutcome {
    if !host.is_macos() {
        return ProbeOutcome::Observed(ServiceFacts {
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
        });
    }

    let loaded = match launchctl_loaded(host, HELPER_LABEL) {
        Ok(loaded) => loaded,
        Err(detail) => return ProbeOutcome::Unknown { detail },
    };

    let (
        helper_reachable,
        installed_protocol_version,
        installed_helper_version,
        installed_runtime_version,
        gateway_running,
    ) = if loaded {
        match host.helper_status() {
            Ok(status) => (
                true,
                Some(status.protocol_version),
                Some(status.helper_version),
                Some(status.runtime_version),
                status.gateway_running,
            ),
            Err(_) => (false, None, None, None, false),
        }
    } else {
        (false, None, None, None, false)
    };

    // Residual checks are only meaningful/owned when the helper service is
    // installed (or the gateway reports running). On a fresh Mac the app is not
    // privileged to read pf state, and treating an unreadable pf as residue
    // would misreport a first-run install as "needs repair". Stop/uninstall
    // execute the explicit residual report before probing.
    let residual = if gateway_running || !loaded {
        ResidualReport::clean()
    } else {
        collect_residual_report(host, ResidualScope::StopGateway, ports)
    };

    ProbeOutcome::Observed(ServiceFacts {
        platform_supported: true,
        installed: loaded,
        loaded,
        helper_reachable,
        gateway_running,
        installed_protocol_version,
        installed_helper_version,
        installed_runtime_version,
        bundled_helper_version: bundled.helper_version.clone(),
        bundled_runtime_version: bundled.runtime_version.clone(),
        residual,
    })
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

    pub fn residual_report(&self, scope: ResidualScope, ports: HostServicePorts) -> ResidualReport {
        collect_residual_report(self.host, scope, ports)
    }

    fn probe_observed(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> Result<ServiceFacts, ServiceOperationOutcome> {
        match self.probe(paths, bundled, ports) {
            ProbeOutcome::Observed(facts) => Ok(facts),
            ProbeOutcome::Unknown { detail } => Err(ServiceOperationOutcome::Failed {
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
        }
    }

    fn verify_installed_current(
        &self,
        paths: &HelperPaths,
        bundled: &BundledVersions,
        ports: HostServicePorts,
    ) -> Option<(HostServiceState, ServiceFacts)> {
        let facts = match self.probe(paths, bundled, ports) {
            ProbeOutcome::Observed(facts) => facts,
            ProbeOutcome::Unknown { .. } => return None,
        };
        if !facts.installed
            || !facts.helper_reachable
            || !facts.residual.is_clean()
            || !facts.versions_match()
        {
            return None;
        }
        let state = reconcile_facts(&facts);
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
        match self.probe(paths, bundled, ports) {
            ProbeOutcome::Observed(facts) => {
                let state = reconcile_facts(&facts);
                if matches!(
                    state,
                    HostServiceState::Installed | HostServiceState::Running
                ) {
                    ServiceOperationOutcome::Completed { state, facts }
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
            ProbeOutcome::Unknown { detail } => ServiceOperationOutcome::Failed {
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
        if let Some(failed) = self.verify_bundled(paths) {
            return failed;
        }
        if let Some((state, facts)) = self.verify_installed_current(paths, bundled, ports) {
            return ServiceOperationOutcome::Completed { state, facts };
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
        if let Some(failed) = self.verify_bundled(paths) {
            return failed;
        }
        let facts = match self.probe_observed(paths, bundled, ports) {
            Ok(facts) => facts,
            Err(outcome) => return outcome,
        };
        if !facts.installed {
            return ServiceOperationOutcome::Failed {
                step: "verify-installed",
                detail: "background service is not installed".into(),
                residual: facts.residual,
            };
        }
        if facts.helper_reachable
            && facts.residual.is_clean()
            && facts.versions_match()
            && matches!(
                reconcile_facts(&facts),
                HostServiceState::Installed | HostServiceState::Running
            )
        {
            let state = reconcile_facts(&facts);
            return ServiceOperationOutcome::Completed { state, facts };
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
        if let Err(detail) = self.host.stop_gateway() {
            return ServiceOperationOutcome::Failed {
                step: "stop-gateway",
                detail,
                residual: self.residual_report(ResidualScope::StopGateway, ports),
            };
        }
        // Fresh install path: the helper is not registered, the gateway is not
        // running and no gateway state exists, so there is nothing of ours to
        // clean. Unprivileged pf reads on a fresh Mac would otherwise report
        // "unknown" (chicken-and-egg before the helper exists).
        if let ProbeOutcome::Observed(facts) = self.probe(paths, bundled, ports) {
            if !facts.installed
                && !facts.gateway_running
                && matches!(read_gateway_state(self.host), GatewayStateRead::Absent)
            {
                let state = reconcile_facts(&facts);
                return ServiceOperationOutcome::Completed { state, facts };
            }
        }
        let residual = self.residual_report(ResidualScope::StopGateway, ports);
        if !residual.is_clean() {
            return ServiceOperationOutcome::Failed {
                step: "cleanup-network",
                detail: "network settings are still present or could not be verified after stop"
                    .into(),
                residual,
            };
        }
        match self.probe(paths, bundled, ports) {
            ProbeOutcome::Observed(facts) => {
                if facts.gateway_running {
                    return ServiceOperationOutcome::Failed {
                        step: "verify-stop",
                        detail: "gateway still reports running after stop".into(),
                        residual: facts.residual.clone(),
                    };
                }
                if !facts.residual.is_clean() {
                    return ServiceOperationOutcome::Failed {
                        step: "verify-stop",
                        detail: "network cleanup could not be verified".into(),
                        residual: facts.residual.clone(),
                    };
                }
                let state = reconcile_facts(&facts);
                ServiceOperationOutcome::Completed { state, facts }
            }
            ProbeOutcome::Unknown { detail } => ServiceOperationOutcome::Failed {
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
        if !residual.is_clean() {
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
        match self.probe(paths, bundled, ports) {
            ProbeOutcome::Observed(facts) => UninstallOutcome {
                service: ServiceOperationOutcome::Completed {
                    state: HostServiceState::Uninstalled,
                    facts,
                },
                data,
            },
            ProbeOutcome::Unknown { detail } => UninstallOutcome {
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
            } else {
                self.set_command(&launchctl_key(HELPER_LABEL), not_found(HELPER_LABEL));
                *self.helper.borrow_mut() = Err(BLOCKED_HELPER_IPC.to_string());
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
                        }
                    }
                    SystemAuthorizationAction::UnregisterDaemon => {
                        let result = match self.unregister_command.borrow().clone() {
                            Some(result) => result,
                            None => not_found(HELPER_LABEL),
                        };
                        self.set_command(&launchctl_key(HELPER_LABEL), result);
                        *self.helper.borrow_mut() = Err(BLOCKED_HELPER_IPC.to_string());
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
        assert!(xml.contains("<key>MachServices</key>"));
        assert!(xml.contains("<key>RunAtLoad</key>\n    <false/>"));
        assert!(xml.contains("<key>KeepAlive</key>\n    <false/>"));
        assert!(!xml.contains("ProgramArguments"));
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
}
