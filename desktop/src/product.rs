//! User product state machine, automatic access-mode selection and user-copy
//! mapping (contract: `docs/product/desktop-user-product-contract.md`, MIN-94).
//!
//! This module is pure: it never reads files, sockets, SQLite or the backend.
//! `AppState` maps real bridge/gateway/traffic facts into [`ProductSignals`] and
//! renders the resulting [`ProductOverview`]. Unknown facts stay unknown; no
//! function here may invent a "connected" state.

/// What the user is trying to do. Internal backend choices (HTTP proxy / TUN /
/// WireGuard client) are derived from this, never asked up front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserGoal {
    /// Debug web/app requests from this device or a device that supports an
    /// explicit HTTP proxy.
    DebugWebRequests,
    /// Give an app or a whole device that does not read proxy settings internet
    /// access through this Mac on the same LAN.
    WholeDevice,
    /// Reach the device proxy from a different network / a device that only
    /// runs a VPN client.
    CrossNetwork,
}

impl UserGoal {
    pub const ALL: [Self; 3] = [
        Self::DebugWebRequests,
        Self::WholeDevice,
        Self::CrossNetwork,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::DebugWebRequests => "debug-web",
            Self::WholeDevice => "whole-device",
            Self::CrossNetwork => "cross-network",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::DebugWebRequests => "调试网页/App 请求",
            Self::WholeDevice => "接入不读取代理的 App/整台设备",
            Self::CrossNetwork => "跨网络接入设备代理",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::DebugWebRequests => {
                "查看并分析某个网页或 App 发出的请求；适合能设置 HTTP 代理的设备。"
            }
            Self::WholeDevice => {
                "让不读取代理设置的 App 或整台设备通过这台 Mac 上网；设备与 Mac 需在同一局域网。"
            }
            Self::CrossNetwork => {
                "设备不在同一局域网，或只能使用 VPN 客户端时使用；设备端需要安装 WireGuard。"
            }
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|goal| goal.id() == id)
    }
}

/// The user-visible access mode chosen automatically (or overridden in advanced
/// settings only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessMode {
    HttpProxy,
    LanGateway,
    WireGuard,
}

impl Default for AccessMode {
    fn default() -> Self {
        Self::HttpProxy
    }
}

impl AccessMode {
    pub const ALL: [Self; 3] = [Self::HttpProxy, Self::LanGateway, Self::WireGuard];

    pub fn id(self) -> &'static str {
        match self {
            Self::HttpProxy => "http-proxy",
            Self::LanGateway => "lan-gateway",
            Self::WireGuard => "wireguard",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HttpProxy => "HTTP 代理",
            Self::LanGateway => "局域网透明网关",
            Self::WireGuard => "WireGuard",
        }
    }

    pub fn explanation(self) -> &'static str {
        match self {
            Self::HttpProxy => "使用 HTTP 代理：在设备或应用的代理设置中填写显示的地址即可开始。",
            Self::LanGateway => {
                "使用局域网透明网关：设备无需支持代理，只需把 Wi‑Fi 网关指向这台 Mac。"
            }
            Self::WireGuard => {
                "使用 WireGuard：设备需安装 WireGuard 客户端并导入配置；可在不同网络间使用。"
            }
        }
    }

    pub fn requirements(self) -> &'static str {
        match self {
            Self::HttpProxy => {
                "设备或应用能设置 HTTP 代理；查看 HTTPS 内容前需要在该设备安装并信任 ProxyBot 证书。"
            }
            Self::LanGateway => {
                "仅 macOS 主机可用；设备与 Mac 在同一局域网；需要允许 ProxyBot 准备后台服务。"
            }
            Self::WireGuard => {
                "设备端需要安装 WireGuard 客户端并导入连接配置；透明捕获范围以实际运行时为准。"
            }
        }
    }
}

/// Runtime/device capabilities used by the automatic mode selection. Every
/// field must come from a real check; `None` means "unknown", never "true".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModeCapabilities {
    pub lan_ip_available: bool,
    pub gateway_platform_supported: bool,
    pub gateway_runtime_ready: bool,
    pub helper_authorized: bool,
    pub wireguard_available: bool,
    /// `None` = not asked / unknown, `Some(false)` = device cannot set a proxy.
    pub client_can_set_proxy: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeDecision {
    pub mode: AccessMode,
    pub reason: &'static str,
    pub fallback_from: Option<AccessMode>,
}

/// Contract section 3: automatic mode selection with honest fallback.
pub fn select_mode(goal: UserGoal, caps: &ModeCapabilities) -> ModeDecision {
    let gateway_ready = caps.gateway_platform_supported
        && caps.lan_ip_available
        && caps.gateway_runtime_ready
        && caps.helper_authorized;
    match goal {
        UserGoal::DebugWebRequests => {
            if caps.client_can_set_proxy == Some(false) {
                // The client cannot set an explicit proxy: fall back to the
                // whole-device gateway, or WireGuard across networks.
                let decision = select_mode(UserGoal::WholeDevice, caps);
                ModeDecision {
                    reason: match decision.mode {
                        AccessMode::LanGateway => {
                            "该客户端不能设置 HTTP 代理；改用局域网透明网关。"
                        }
                        AccessMode::WireGuard => {
                            "该客户端不能设置 HTTP 代理且网关不可用；改用 WireGuard（设备需安装客户端）。"
                        }
                        AccessMode::HttpProxy => decision.reason,
                    },
                    fallback_from: Some(AccessMode::HttpProxy),
                    ..decision
                }
            } else {
                ModeDecision {
                    mode: AccessMode::HttpProxy,
                    reason: "客户端可配置 HTTP 代理：显式代理优先，无需额外授权。",
                    fallback_from: None,
                }
            }
        }
        UserGoal::WholeDevice => {
            if gateway_ready {
                ModeDecision {
                    mode: AccessMode::LanGateway,
                    reason: "设备不读取代理但可设置局域网网关；当前 Mac 可用局域网地址且后台服务已授权。",
                    fallback_from: None,
                }
            } else if caps.client_can_set_proxy != Some(false) {
                ModeDecision {
                    mode: AccessMode::HttpProxy,
                    reason: gateway_unavailable_reason(caps),
                    fallback_from: Some(AccessMode::LanGateway),
                }
            } else if caps.wireguard_available {
                ModeDecision {
                    mode: AccessMode::WireGuard,
                    reason: "该设备无法设置代理且当前无法使用局域网透明网关；改用 WireGuard（设备需安装客户端）。",
                    fallback_from: Some(AccessMode::LanGateway),
                }
            } else {
                ModeDecision {
                    mode: AccessMode::HttpProxy,
                    reason: "无法使用局域网透明网关，也未确认设备能力；默认 HTTP 代理，请确认设备能否设置代理。",
                    fallback_from: Some(AccessMode::LanGateway),
                }
            }
        }
        UserGoal::CrossNetwork => {
            if caps.wireguard_available {
                ModeDecision {
                    mode: AccessMode::WireGuard,
                    reason: "跨网络接入：设备端安装 WireGuard 客户端并导入配置后使用。",
                    fallback_from: None,
                }
            } else {
                ModeDecision {
                    mode: AccessMode::HttpProxy,
                    reason: "当前安装不可用 WireGuard 运行组件；改用 HTTP 代理，仅适用于设备与主机可互通的场景。",
                    fallback_from: Some(AccessMode::WireGuard),
                }
            }
        }
    }
}

fn gateway_unavailable_reason(caps: &ModeCapabilities) -> &'static str {
    if !caps.gateway_platform_supported {
        "当前系统不支持局域网透明网关；改用 HTTP 代理。"
    } else if !caps.gateway_runtime_ready {
        "安装的网关运行组件未就绪，需要修复安装；先用 HTTP 代理。"
    } else if !caps.lan_ip_available {
        "未找到可用局域网地址；改用 HTTP 代理。"
    } else {
        "后台服务尚未授权；可先授权，或先用 HTTP 代理。"
    }
}

/// Unified user-facing state machine (contract section 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserStatus {
    NotReady,
    NeedsAuthorization,
    WaitingForDevice,
    Connected,
    Degraded,
    Recovering,
    Stopped,
}

impl UserStatus {
    pub fn label(self) -> &'static str {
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

    pub fn primary_action(self, mode: AccessMode) -> UserAction {
        match self {
            Self::NotReady => UserAction::Start,
            Self::NeedsAuthorization => UserAction::Authorize,
            Self::WaitingForDevice => UserAction::ShowSteps,
            Self::Connected => UserAction::StopAndRestore,
            Self::Degraded => UserAction::Repair,
            Self::Recovering => UserAction::Wait,
            Self::Stopped => UserAction::Restart,
        }
        .with_mode(mode)
    }

    pub fn secondary_action(self) -> Option<UserAction> {
        match self {
            Self::NotReady => Some(UserAction::AdvancedDiagnostics),
            Self::NeedsAuthorization => Some(UserAction::UseHttpProxy),
            Self::WaitingForDevice => Some(UserAction::CheckAgain),
            Self::Connected => Some(UserAction::TestConnection),
            Self::Degraded => Some(UserAction::AdvancedDiagnostics),
            Self::Recovering => None,
            Self::Stopped => Some(UserAction::AdvancedDiagnostics),
        }
    }
}

/// One primary action per state plus at most one secondary action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserAction {
    Start,
    Restart,
    StopAndRestore,
    Authorize,
    Repair,
    TestConnection,
    ShowSteps,
    CheckAgain,
    UseHttpProxy,
    AdvancedDiagnostics,
    Wait,
}

impl UserAction {
    fn with_mode(self, _mode: AccessMode) -> Self {
        self
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "开始",
            Self::Restart => "重新开始",
            Self::StopAndRestore => "停止并恢复",
            Self::Authorize => "授权后台服务",
            Self::Repair => "修复连接",
            Self::TestConnection => "测试连接",
            Self::ShowSteps => "查看连接步骤",
            Self::CheckAgain => "重新检测",
            Self::UseHttpProxy => "改用 HTTP 代理",
            Self::AdvancedDiagnostics => "查看原因",
            Self::Wait => "正在恢复，请稍候",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Start => "product-primary-start",
            Self::Restart => "product-primary-restart",
            Self::StopAndRestore => "product-primary-stop",
            Self::Authorize => "product-primary-authorize",
            Self::Repair => "product-primary-repair",
            Self::TestConnection => "product-secondary-test",
            Self::ShowSteps => "product-primary-steps",
            Self::CheckAgain => "product-secondary-retry",
            Self::UseHttpProxy => "product-secondary-use-http",
            Self::AdvancedDiagnostics => "product-secondary-diagnostics",
            Self::Wait => "product-primary-wait",
        }
    }
}

/// Result of an explicit connection test. Only real observed traffic can mark
/// `Passed`; everything else is `Failed`/`NotRun` with a next step.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TestState {
    #[default]
    NotRun,
    Running {
        target_url: String,
    },
    Passed {
        observed_requests: u64,
    },
    Failed {
        reason: &'static str,
    },
}

impl TestState {
    pub fn label(&self) -> String {
        match self {
            Self::NotRun => "尚未测试".into(),
            Self::Running { target_url } => {
                format!("正在等待设备打开 {target_url}")
            }
            Self::Passed { observed_requests } => {
                format!("已通过（观察到 {observed_requests} 条请求）")
            }
            Self::Failed { reason } => format!("未通过：{reason}"),
        }
    }
}

/// Errors/conditions mapped to user copy, recommended action and a technical
/// detail hint kept for advanced diagnostics (contract section 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserIssue {
    CaNotTrusted,
    CertPinning,
    NoLan,
    PortInUse,
    HelperNotRunning,
    RuntimeMissing,
    NetworkChanged,
    RecoveryFailed,
    DeviceOffline,
    NoTraffic,
    QuicOnly,
}

impl UserIssue {
    pub const ALL: [Self; 11] = [
        Self::CaNotTrusted,
        Self::CertPinning,
        Self::NoLan,
        Self::PortInUse,
        Self::HelperNotRunning,
        Self::RuntimeMissing,
        Self::NetworkChanged,
        Self::RecoveryFailed,
        Self::DeviceOffline,
        Self::NoTraffic,
        Self::QuicOnly,
    ];

    pub fn user_message(self) -> &'static str {
        match self {
            Self::CaNotTrusted => "证书还没被这台设备信任，HTTPS 暂时无法解密。",
            Self::CertPinning => "这个 App 校验了证书，无法解密它的 HTTPS；其他流量不受影响。",
            Self::NoLan => "没有找到可用的局域网地址，请确认已连接 Wi‑Fi 或网线。",
            Self::PortInUse => "端口被占用，请在设置中换一个端口。",
            Self::HelperNotRunning => "后台服务未运行或未授权。",
            Self::RuntimeMissing => "安装不完整，需要修复安装。",
            Self::NetworkChanged => "网络发生了变化，正在恢复连接。",
            Self::RecoveryFailed => "自动恢复失败，部分网络设置可能还保留着。",
            Self::DeviceOffline => "设备当前不在线。",
            Self::NoTraffic => "没有捕获到预期流量。",
            Self::QuicOnly => {
                "这条流量使用 UDP/QUIC，可能没有被捕获；可尝试阻断 QUIC 让应用回退 HTTPS。"
            }
        }
    }

    pub fn next_action(self) -> &'static str {
        match self {
            Self::CaNotTrusted => "重新安装并信任证书",
            Self::CertPinning => "跳过该 App，或改用直通规则",
            Self::NoLan => "重试，或改用 HTTP 代理",
            Self::PortInUse => "打开设置更换端口",
            Self::HelperNotRunning => "授权或修复后台服务",
            Self::RuntimeMissing => "修复安装或重新安装",
            Self::NetworkChanged => "等待自动恢复",
            Self::RecoveryFailed => "再次修复，或查看手动恢复步骤",
            Self::DeviceOffline => "重新检测设备",
            Self::NoTraffic => "检查代理或 VPN 是否生效",
            Self::QuicOnly => "启用阻断 QUIC 尝试回退 HTTPS",
        }
    }

    /// Raw/internal detail is only shown inside advanced diagnostics.
    pub fn technical_hint(self) -> &'static str {
        match self {
            Self::CaNotTrusted => "CA trust store check / fingerprint / install path",
            Self::CertPinning => "TLS failure record (redacted target)",
            Self::NoLan => "enumerated interfaces and exclusion reasons (TUN/VPN/loopback)",
            Self::PortInUse => "port + listener owner (redacted)",
            Self::HelperNotRunning => "service state / helper version / exit code",
            Self::RuntimeMissing => "component name, expected/actual sha256 and version",
            Self::NetworkChanged => "old/new LAN IP and transition timeline",
            Self::RecoveryFailed => "residual pf/forward/NAT/DNS/listener checks",
            Self::DeviceOffline => "last handshake / last-seen timestamp",
            Self::NoTraffic => "recent request list, test request id, capture counters",
            Self::QuicOnly => "protocol, counter, SNI",
        }
    }
}

/// Map a raw/internal error string (as produced by the backend bridge) to one
/// of the user-facing issues. Unknown errors return `None` and must be shown
/// in advanced diagnostics rather than guessed.
pub fn issue_for_error(raw: &str) -> Option<UserIssue> {
    let text = raw.to_ascii_lowercase();
    let has = |needle: &str| text.contains(needle);
    if has("certificate") && has("trust") || has("ca_not_trusted") || has("ca not trusted") {
        Some(UserIssue::CaNotTrusted)
    } else if has("pin") || has("certificate pin") {
        Some(UserIssue::CertPinning)
    } else if has("no usable lan") || has("no lan") || has("lan ip") {
        Some(UserIssue::NoLan)
    } else if has("address already in use") || has("port") && has("in use") || has("port occupied")
    {
        Some(UserIssue::PortInUse)
    } else if has("helper") && (has("not running") || has("unauthorized") || has("not authorized"))
        || has("background service") && has("not")
    {
        Some(UserIssue::HelperNotRunning)
    } else if has("runtime") && (has("missing") || has("corrupt") || has("hash") || has("broken"))
        || has("installation is incomplete")
    {
        Some(UserIssue::RuntimeMissing)
    } else if has("recovery failed") || has("restore failed") {
        Some(UserIssue::RecoveryFailed)
    } else if has("network changed") || has("lan changed") || has("network change") {
        Some(UserIssue::NetworkChanged)
    } else if has("device offline") || has("peer offline") || has("not online") {
        Some(UserIssue::DeviceOffline)
    } else if has("no traffic") || has("no requests captured") {
        Some(UserIssue::NoTraffic)
    } else if has("quic") || has("udp") && has("not captured") {
        Some(UserIssue::QuicOnly)
    } else {
        None
    }
}

/// Facts the product overview is allowed to use. All fields come from real
/// shell/backend state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProductSignals {
    pub snapshot_ready: bool,
    pub bridge_connected: bool,
    pub operation_pending: bool,
    pub bridge_closed: bool,
    pub service_stopped: bool,
    pub goal: Option<UserGoal>,
    pub mode: AccessMode,
    pub mode_reason: &'static str,
    pub gateway_health: String,
    pub gateway_active: bool,
    pub gateway_recovering: bool,
    pub gateway_recovery_failed: bool,
    pub helper_needs_authorization: bool,
    pub runtime_ready: bool,
    pub lan_available: bool,
    pub connected_device_count: usize,
    pub device_names: Vec<String>,
    pub recent_capture_ms: Option<i64>,
    pub now_ms: i64,
    pub test: TestState,
    pub last_issue: Option<UserIssue>,
}

/// Derived, renderable overview for the Home page. `mode` defaults to HTTP
/// proxy until a real goal/capability check selects another mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductOverview {
    pub status: UserStatus,
    pub status_label: &'static str,
    pub mode: AccessMode,
    pub mode_label: &'static str,
    pub mode_explanation: &'static str,
    pub mode_requirements: &'static str,
    pub mode_reason: &'static str,
    pub primary_action: UserAction,
    pub secondary_action: Option<UserAction>,
    pub primary_enabled: bool,
    pub summary: String,
    pub connected_devices: usize,
    pub device_names: Vec<String>,
    pub last_capture_label: String,
    pub test: TestState,
    pub issue_message: Option<&'static str>,
    pub issue_next_action: Option<&'static str>,
}

impl Default for ProductOverview {
    fn default() -> Self {
        Self {
            status: UserStatus::NotReady,
            status_label: UserStatus::NotReady.label(),
            mode: AccessMode::HttpProxy,
            mode_label: AccessMode::HttpProxy.label(),
            mode_explanation: AccessMode::HttpProxy.explanation(),
            mode_requirements: AccessMode::HttpProxy.requirements(),
            mode_reason: "尚未选择目标",
            primary_action: UserAction::Start,
            secondary_action: Some(UserAction::AdvancedDiagnostics),
            primary_enabled: false,
            summary: "正在读取后台状态".into(),
            connected_devices: 0,
            device_names: Vec::new(),
            last_capture_label: "暂无".into(),
            test: TestState::NotRun,
            issue_message: None,
            issue_next_action: None,
        }
    }
}

/// Derive the Home overview from real facts only (contract sections 4/5).
pub fn overview(signals: &ProductSignals) -> ProductOverview {
    let status = derive_status(signals);
    let primary_action = status.primary_action(signals.mode);
    let primary_enabled = !matches!(status, UserStatus::Recovering)
        && !signals.operation_pending
        && !signals.bridge_closed
        && !(status == UserStatus::NotReady && !signals.snapshot_ready);
    let last_capture_label = match signals.recent_capture_ms {
        Some(ts) if ts > 0 && signals.now_ms >= ts => {
            let age_s = (signals.now_ms - ts) / 1000;
            format!("{age_s} 秒前")
        }
        Some(ts) if ts > 0 => "刚刚".into(),
        _ => "暂无".into(),
    };
    let summary = status_summary(status, signals);
    ProductOverview {
        status,
        status_label: status.label(),
        mode: signals.mode,
        mode_label: signals.mode.label(),
        mode_explanation: signals.mode.explanation(),
        mode_requirements: signals.mode.requirements(),
        mode_reason: signals.mode_reason,
        primary_action,
        secondary_action: status.secondary_action(),
        primary_enabled,
        summary,
        connected_devices: signals.connected_device_count,
        device_names: signals.device_names.clone(),
        last_capture_label,
        test: signals.test.clone(),
        issue_message: signals.last_issue.map(UserIssue::user_message),
        issue_next_action: signals.last_issue.map(UserIssue::next_action),
    }
}

fn derive_status(signals: &ProductSignals) -> UserStatus {
    if signals.gateway_recovering || signals.operation_pending {
        return UserStatus::Recovering;
    }
    if signals.service_stopped {
        return UserStatus::Stopped;
    }
    if !signals.snapshot_ready {
        return UserStatus::NotReady;
    }
    if signals.helper_needs_authorization && signals.mode == AccessMode::LanGateway {
        return UserStatus::NeedsAuthorization;
    }
    if !signals.runtime_ready {
        return UserStatus::Degraded;
    }
    if signals.gateway_recovery_failed {
        return UserStatus::Degraded;
    }
    if signals.mode == AccessMode::LanGateway && signals.gateway_active && !signals.bridge_connected
    {
        return UserStatus::Degraded;
    }
    if !signals.bridge_connected {
        return UserStatus::NotReady;
    }
    if signals.mode == AccessMode::LanGateway {
        let health = signals.gateway_health.to_ascii_lowercase();
        if health == "running" || health == "ok" || health == "healthy" {
            if signals.connected_device_count == 0 {
                return UserStatus::WaitingForDevice;
            }
            return UserStatus::Connected;
        }
        if health == "stopped" || health.is_empty() {
            return UserStatus::WaitingForDevice;
        }
        if health == "starting" || health == "stopping" {
            return UserStatus::Recovering;
        }
        if health == "recovery_failed"
            || health == "exited"
            || health == "stale"
            || health == "unknown"
        {
            return UserStatus::Degraded;
        }
        if signals.gateway_active {
            return UserStatus::Degraded;
        }
        return UserStatus::WaitingForDevice;
    }
    if signals.mode == AccessMode::WireGuard {
        if signals.connected_device_count == 0 {
            return UserStatus::WaitingForDevice;
        }
        return UserStatus::Connected;
    }
    // HTTP proxy: the local listener is part of the connected engine runtime.
    UserStatus::Connected
}

fn status_summary(status: UserStatus, signals: &ProductSignals) -> String {
    match status {
        UserStatus::NotReady => "服务尚未准备好；开始后将读取真实连接状态。".into(),
        UserStatus::NeedsAuthorization => {
            "需要允许 ProxyBot 准备后台服务，之后即可使用局域网透明网关。".into()
        }
        UserStatus::WaitingForDevice => {
            if signals.last_issue == Some(UserIssue::NoLan) {
                "没有找到可用的局域网地址；请确认已连接 Wi‑Fi 或网线。".into()
            } else {
                format!(
                    "{} · 等待设备接入（{} 台已连接）。",
                    signals.mode.label(),
                    signals.connected_device_count
                )
            }
        }
        UserStatus::Connected => format!(
            "{} · {} 台设备已连接。",
            signals.mode.label(),
            signals.connected_device_count
        ),
        UserStatus::Degraded => match signals.last_issue {
            Some(issue) => format!("{} 下一步：{}", issue.user_message(), issue.next_action()),
            None if !signals.runtime_ready => "安装不完整，需要修复安装。".into(),
            None => "连接只部分可用；请先查看原因，不要继续修改网络。".into(),
        },
        UserStatus::Recovering => "正在恢复网络与连接，请稍候…".into(),
        UserStatus::Stopped => "已停止，网络设置已恢复。".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> ModeCapabilities {
        ModeCapabilities {
            lan_ip_available: true,
            gateway_platform_supported: true,
            gateway_runtime_ready: true,
            helper_authorized: true,
            wireguard_available: true,
            client_can_set_proxy: Some(true),
        }
    }

    #[test]
    fn explicit_proxy_is_preferred_for_web_debugging() {
        let decision = select_mode(UserGoal::DebugWebRequests, &caps());
        assert_eq!(decision.mode, AccessMode::HttpProxy);
        assert_eq!(decision.fallback_from, None);
    }

    #[test]
    fn whole_device_uses_gateway_when_ready_and_falls_back_honestly() {
        let ready = select_mode(UserGoal::WholeDevice, &caps());
        assert_eq!(ready.mode, AccessMode::LanGateway);

        let mut no_helper = caps();
        no_helper.helper_authorized = false;
        let fallback = select_mode(UserGoal::WholeDevice, &no_helper);
        assert_eq!(fallback.mode, AccessMode::HttpProxy);
        assert_eq!(fallback.fallback_from, Some(AccessMode::LanGateway));
        assert!(fallback.reason.contains("授权"));

        let mut no_lan = caps();
        no_lan.lan_ip_available = false;
        assert_eq!(
            select_mode(UserGoal::WholeDevice, &no_lan).mode,
            AccessMode::HttpProxy
        );

        let mut no_runtime = caps();
        no_runtime.gateway_runtime_ready = false;
        let decision = select_mode(UserGoal::WholeDevice, &no_runtime);
        assert_eq!(decision.mode, AccessMode::HttpProxy);
        assert!(decision.reason.contains("修复安装"));
    }

    #[test]
    fn cross_network_selects_wireguard_and_requires_client() {
        let decision = select_mode(UserGoal::CrossNetwork, &caps());
        assert_eq!(decision.mode, AccessMode::WireGuard);
        assert!(decision.reason.contains("WireGuard 客户端"));
        let mut no_wg = caps();
        no_wg.wireguard_available = false;
        let fallback = select_mode(UserGoal::CrossNetwork, &no_wg);
        assert_eq!(fallback.mode, AccessMode::HttpProxy);
        assert_eq!(fallback.fallback_from, Some(AccessMode::WireGuard));
    }

    #[test]
    fn unknown_device_capability_defaults_to_http_proxy_not_gateway() {
        let mut unknown = caps();
        unknown.client_can_set_proxy = None;
        let decision = select_mode(UserGoal::DebugWebRequests, &unknown);
        assert_eq!(decision.mode, AccessMode::HttpProxy);
    }

    #[test]
    fn every_status_has_one_primary_and_at_most_one_secondary() {
        for status in [
            UserStatus::NotReady,
            UserStatus::NeedsAuthorization,
            UserStatus::WaitingForDevice,
            UserStatus::Connected,
            UserStatus::Degraded,
            UserStatus::Recovering,
            UserStatus::Stopped,
        ] {
            let primary = status.primary_action(AccessMode::HttpProxy);
            assert!(!primary.label().is_empty());
            assert!(!primary.key().is_empty());
            let secondary = status.secondary_action();
            if let Some(secondary) = secondary {
                assert_ne!(secondary, primary);
            }
            for forbidden in [
                "doctor",
                "lease",
                "flow",
                "lifecycle",
                "rotate",
                "revoke",
                "sing-box",
                "LaunchDaemon",
                "sudo",
                "TUN",
                "pf",
                "Traffic",
                "Gateway",
                "Setup",
            ] {
                assert!(
                    !primary.label().contains(forbidden),
                    "{status:?} primary leaks {forbidden}"
                );
                if let Some(secondary) = secondary {
                    assert!(
                        !secondary.label().contains(forbidden),
                        "{status:?} secondary leaks {forbidden}"
                    );
                }
            }
        }
    }

    #[test]
    fn user_issue_copy_has_no_internal_terms_and_has_next_step() {
        for issue in UserIssue::ALL {
            let message = issue.user_message();
            let action = issue.next_action();
            assert!(!message.is_empty());
            assert!(!action.is_empty());
            for forbidden in [
                "doctor",
                "lease",
                "flow counters",
                "lifecycle",
                "peer rotate",
                "revoke",
                "sing-box",
                "LaunchDaemon",
                "sudo",
                "TUN/pf",
                "confirmed",
                "inferred",
                "unknown",
                "PROXYBOT_",
            ] {
                assert!(
                    !message.contains(forbidden),
                    "{issue:?} user message leaks {forbidden:?}: {message}"
                );
                assert!(
                    !action.contains(forbidden),
                    "{issue:?} next action leaks {forbidden:?}: {action}"
                );
            }
        }
    }

    #[test]
    fn raw_error_mapping_is_honest() {
        assert_eq!(
            issue_for_error("CA certificate is not trusted by this device"),
            Some(UserIssue::CaNotTrusted)
        );
        assert_eq!(
            issue_for_error("certificate pinning rejected"),
            Some(UserIssue::CertPinning)
        );
        assert_eq!(issue_for_error("no usable lan ip"), Some(UserIssue::NoLan));
        assert_eq!(
            issue_for_error("address already in use"),
            Some(UserIssue::PortInUse)
        );
        assert_eq!(
            issue_for_error("helper not running"),
            Some(UserIssue::HelperNotRunning)
        );
        assert_eq!(
            issue_for_error("bundled runtime missing component sing-box"),
            Some(UserIssue::RuntimeMissing)
        );
        assert_eq!(
            issue_for_error("network changed after wake"),
            Some(UserIssue::NetworkChanged)
        );
        assert_eq!(
            issue_for_error("recovery failed: pf rules remain"),
            Some(UserIssue::RecoveryFailed)
        );
        assert_eq!(
            issue_for_error("device offline"),
            Some(UserIssue::DeviceOffline)
        );
        assert_eq!(
            issue_for_error("no traffic observed"),
            Some(UserIssue::NoTraffic)
        );
        assert_eq!(issue_for_error("QUIC only"), Some(UserIssue::QuicOnly));
        assert_eq!(issue_for_error("totally unexpected failure"), None);
    }

    #[test]
    fn overview_never_reports_connected_without_real_signals() {
        let mut signals = ProductSignals {
            snapshot_ready: false,
            ..Default::default()
        };
        let first = overview(&signals);
        assert_eq!(first.status, UserStatus::NotReady);
        assert!(!first.primary_enabled);

        signals.snapshot_ready = true;
        signals.bridge_connected = true;
        signals.runtime_ready = true;
        let second = overview(&signals);
        assert_eq!(second.status, UserStatus::Connected);
        assert_eq!(second.primary_action, UserAction::StopAndRestore);

        signals.service_stopped = true;
        let third = overview(&signals);
        assert_eq!(third.status, UserStatus::Stopped);
        assert_eq!(third.primary_action, UserAction::Restart);

        signals.service_stopped = false;
        signals.runtime_ready = false;
        let fourth = overview(&signals);
        assert_eq!(fourth.status, UserStatus::Degraded);
        assert_ne!(fourth.primary_action, UserAction::StopAndRestore);
    }

    #[test]
    fn gateway_status_waits_for_device_then_degrades_on_failure() {
        let base = ProductSignals {
            snapshot_ready: true,
            bridge_connected: true,
            mode: AccessMode::LanGateway,
            gateway_health: "running".into(),
            runtime_ready: true,
            ..Default::default()
        };
        let waiting = overview(&base);
        assert_eq!(waiting.status, UserStatus::WaitingForDevice);

        let mut connected = base.clone();
        connected.connected_device_count = 1;
        connected.device_names = vec!["My Phone".into()];
        let connected_view = overview(&connected);
        assert_eq!(connected_view.status, UserStatus::Connected);
        assert_eq!(connected_view.connected_devices, 1);

        let mut failed = base.clone();
        failed.gateway_recovery_failed = true;
        let failed_view = overview(&failed);
        assert_eq!(failed_view.status, UserStatus::Degraded);
        assert!(
            failed_view.summary.contains("自动恢复失败")
                || failed_view.summary.contains("原因")
                || failed_view.summary.contains("部分")
        );
    }

    #[test]
    fn recovering_disables_primary_action() {
        let signals = ProductSignals {
            snapshot_ready: true,
            bridge_connected: true,
            operation_pending: true,
            ..Default::default()
        };
        let overview = overview(&signals);
        assert_eq!(overview.status, UserStatus::Recovering);
        assert!(!overview.primary_enabled);
        assert_eq!(overview.secondary_action, None);
    }
}
