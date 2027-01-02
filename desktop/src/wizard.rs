//! Three four-step onboarding wizards (MIN-98): HTTP proxy, LAN transparent
//! gateway and WireGuard.
//!
//! The model is pure and never stores one-time peer configs, QR payloads, CA
//! private keys or bodies. The persistent part (`WizardState`) only remembers
//! the goal, selected mode, device kind, step index and pause flag so the user
//! can resume after quitting.
//!
//! Contract references (`docs/product/desktop-user-product-contract.md`):
//! sections 1 (journeys), 3 (mode selection), 4 (states), 5 (error copy).

use crate::product::{AccessMode, TestState, UserGoal};
use std::path::{Path, PathBuf};

pub const WIZARD_FILE: &str = "wizard.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Android,
    Ios,
    MacOs,
    Windows,
}

impl DeviceKind {
    pub const ALL: [Self; 4] = [Self::Android, Self::Ios, Self::MacOs, Self::Windows];

    pub fn id(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::MacOs => "macos",
            Self::Windows => "windows",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Android => "Android 手机",
            Self::Ios => "iPhone / iPad",
            Self::MacOs => "这台 Mac 上的其他 App",
            Self::Windows => "Windows 电脑",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardPath {
    Http,
    Gateway,
    WireGuard,
}

impl WizardPath {
    pub fn for_mode(mode: AccessMode) -> Self {
        match mode {
            AccessMode::HttpProxy => Self::Http,
            AccessMode::LanGateway => Self::Gateway,
            AccessMode::WireGuard => Self::WireGuard,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Gateway => "gateway",
            Self::WireGuard => "wireguard",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Http => "HTTP 代理",
            Self::Gateway => "局域网透明网关",
            Self::WireGuard => "WireGuard",
        }
    }
}

/// Default-safe persisted wizard progress. No secrets here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizardState {
    pub goal: UserGoal,
    pub mode: AccessMode,
    pub step: usize,
    pub device: DeviceKind,
    pub paused: bool,
    pub finished: bool,
    /// User feedback for the last test step: `None` = not answered,
    /// `Some(true)` = "这一步完成了", `Some(false)` = "没有看到效果".
    pub test_completed: Option<bool>,
}

pub const LAST_STEP: usize = 3;

impl WizardState {
    pub fn new(goal: UserGoal, mode: AccessMode) -> Self {
        Self {
            goal,
            mode,
            step: 0,
            device: DeviceKind::Android,
            paused: false,
            finished: false,
            test_completed: None,
        }
    }

    pub fn path(&self) -> WizardPath {
        WizardPath::for_mode(self.mode)
    }

    pub fn can_next(&self, facts: &WizardFacts) -> bool {
        if self.finished || self.paused {
            return false;
        }
        match self.step {
            0 => step1_ready(self, facts),
            1 => step2_ready(self, facts),
            2 => {
                let test_ok = matches!(facts.test, TestState::Passed { .. })
                    || self.test_completed == Some(true);
                match self.path() {
                    WizardPath::WireGuard => facts.peer_online && test_ok,
                    _ => test_ok,
                }
            }
            3 => facts.stopped_or_confirmed,
            _ => false,
        }
    }

    pub fn next(&mut self, facts: &WizardFacts) -> bool {
        if !self.can_next(facts) {
            return false;
        }
        if self.step >= LAST_STEP {
            self.finished = true;
        } else {
            self.step += 1;
        }
        true
    }

    pub fn back(&mut self) -> bool {
        if self.step == 0 || self.finished {
            return false;
        }
        self.step -= 1;
        self.test_completed = None;
        true
    }

    pub fn pause(&mut self) -> bool {
        if self.paused || self.finished {
            return false;
        }
        self.paused = true;
        true
    }

    pub fn resume(&mut self) -> bool {
        if !self.paused || self.finished {
            return false;
        }
        self.paused = false;
        true
    }

    /// Reset the test answer so the user can retry the current step.
    pub fn retry(&mut self) -> bool {
        if self.finished {
            return false;
        }
        self.test_completed = None;
        self.paused = false;
        true
    }

    pub fn set_device(&mut self, device: DeviceKind) -> bool {
        if self.finished || self.device == device {
            return false;
        }
        self.device = device;
        true
    }

    /// Record the user's answer to the step-3 test prompt. `true` means the user
    /// confirms the expected traffic reached activity; `false` means "没有看到效果"
    /// and keeps the step open with targeted guidance.
    pub fn answer_test(&mut self, completed: bool) -> bool {
        if self.finished || self.step != 2 {
            return false;
        }
        self.test_completed = Some(completed);
        true
    }

    pub fn step_key(&self) -> String {
        format!("wizard-{}-step-{}", self.path().id(), self.step + 1)
    }

    pub fn load(data_dir: &Path) -> Option<Self> {
        let path = data_dir.join(WIZARD_FILE);
        let raw = std::fs::read_to_string(path).ok()?;
        parse_state(&raw)
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let dir = data_dir;
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let path = dir.join(WIZARD_FILE);
        let tmp = dir.join(format!("{WIZARD_FILE}.tmp-{}", std::process::id()));
        let content = encode_state(self);
        std::fs::write(&tmp, content).map_err(|error| error.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|error| {
            let _ = std::fs::remove_file(&tmp);
            error.to_string()
        })
    }
}

fn parse_state(raw: &str) -> Option<WizardState> {
    // The persisted file is a small fixed JSON object written by `encode_state`.
    // Unknown/malformed content is rejected honestly instead of guessing.
    let field = |key: &str| -> Option<String> {
        let needle = format!("\"{key}\"");
        let start = raw.find(&needle)? + needle.len();
        let rest = raw[start..].trim_start();
        let rest = rest.strip_prefix(':')?.trim_start();
        if rest.starts_with('"') {
            let inner = &rest[1..];
            let end = inner.find('"')?;
            Some(inner[..end].to_string())
        } else {
            let end = rest
                .find(|ch: char| matches!(ch, ',' | '}' | '\n' | ' '))
                .unwrap_or(rest.len());
            Some(rest[..end].to_string())
        }
    };
    let goal = UserGoal::from_id(&field("goal")?)?;
    let mode = match field("mode")?.as_str() {
        "http-proxy" => AccessMode::HttpProxy,
        "lan-gateway" => AccessMode::LanGateway,
        "wireguard" => AccessMode::WireGuard,
        _ => return None,
    };
    let step = field("step")?.parse::<usize>().ok()?;
    if step > LAST_STEP {
        return None;
    }
    let device = DeviceKind::from_id(&field("device")?)?;
    let paused = match field("paused")?.as_str() {
        "true" => true,
        "false" => false,
        _ => return None,
    };
    let finished = match field("finished")?.as_str() {
        "true" => true,
        "false" => false,
        _ => return None,
    };
    let test_completed = match field("test_completed")?.as_str() {
        "true" => Some(true),
        "false" => Some(false),
        "null" => None,
        _ => return None,
    };
    Some(WizardState {
        goal,
        mode,
        step,
        device,
        paused,
        finished,
        test_completed,
    })
}

fn encode_state(state: &WizardState) -> String {
    let escape = |value: &str| {
        value
            .chars()
            .map(|ch| match ch {
                '"' => "\\\"".to_string(),
                '\\' => "\\\\".to_string(),
                c if c.is_control() => format!("\\u{:04x}", c as u32),
                c => c.to_string(),
            })
            .collect::<String>()
    };
    let test = match state.test_completed {
        Some(true) => "true",
        Some(false) => "false",
        None => "null",
    };
    format!(
        "{{\n  \"version\": 1,\n  \"goal\": \"{}\",\n  \"mode\": \"{}\",\n  \"step\": {},\n  \"device\": \"{}\",\n  \"paused\": {},\n  \"finished\": {},\n  \"test_completed\": {}\n}}\n",
        escape(state.goal.id()),
        escape(state.mode.id()),
        state.step,
        escape(state.device.id()),
        state.paused,
        state.finished,
        test,
    )
}

/// Real backend/shell facts used to compute per-step completion and copy.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WizardFacts {
    pub snapshot_ready: bool,
    pub lan_ip: String,
    pub proxy_port: u16,
    pub ca_port: u16,
    pub ca_page_url: String,
    pub ca_available: bool,
    pub ca_certificate_present: bool,
    pub gateway_supported: bool,
    pub gateway_runtime_ready: bool,
    pub gateway_authorized: bool,
    pub gateway_running: bool,
    pub gateway_health: String,
    pub peer_count: usize,
    pub peer_config_ready: bool,
    pub peer_online: bool,
    pub test: TestState,
    pub recent_requests: u64,
    pub stopped_or_confirmed: bool,
}

fn step1_ready(state: &WizardState, facts: &WizardFacts) -> bool {
    match state.path() {
        WizardPath::Http => {
            facts.snapshot_ready && (facts.ca_certificate_present || facts.ca_available)
        }
        WizardPath::Gateway => {
            facts.snapshot_ready
                && facts.gateway_supported
                && facts.gateway_runtime_ready
                && facts.gateway_authorized
                && (facts.ca_available || facts.ca_certificate_present)
        }
        WizardPath::WireGuard => facts.snapshot_ready && facts.peer_config_ready,
    }
}

fn step2_ready(state: &WizardState, facts: &WizardFacts) -> bool {
    match state.path() {
        WizardPath::Http => !facts.lan_ip.trim().is_empty() && facts.proxy_port > 0,
        WizardPath::Gateway => !facts.lan_ip.trim().is_empty() && facts.gateway_ready_for_device(),
        WizardPath::WireGuard => facts.peer_count > 0 && facts.peer_config_ready,
    }
}

impl WizardFacts {
    fn gateway_ready_for_device(&self) -> bool {
        self.gateway_supported && self.gateway_runtime_ready && self.gateway_authorized
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Current,
    Done,
    Blocked,
}

impl StepStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "待完成",
            Self::Current => "进行中",
            Self::Done => "已完成",
            Self::Blocked => "需要先处理",
        }
    }
}

/// One rendered step. `body` lines are user-facing; technical strings never
/// go here (they stay in advanced diagnostics).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizardStepView {
    pub key: String,
    pub index: usize,
    pub title: &'static str,
    pub status: StepStatus,
    pub status_label: &'static str,
    pub lines: Vec<String>,
    pub primary_label: &'static str,
    pub primary_key: String,
    /// Shown when the user answers "没有看到效果" / a prerequisite is missing.
    pub guidance: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizardView {
    pub path: WizardPath,
    pub mode_label: &'static str,
    pub goal_label: &'static str,
    pub step_index: usize,
    pub step_count: usize,
    pub paused: bool,
    pub finished: bool,
    pub can_next: bool,
    pub can_back: bool,
    pub steps: Vec<WizardStepView>,
    pub footer_hint: String,
    pub device_label: &'static str,
    pub sensitive_notice: &'static str,
}

pub const SENSITIVE_NOTICE: &str = "一次性连接配置和二维码只在当前步骤显示；不会写入日志、诊断、快照或长期状态，离开或清理后即移除。";

/// Build the complete wizard view from real facts. Every address shown comes
/// from `facts` (which `AppState` fills from the backend-bound setup).
pub fn build_view(state: &WizardState, facts: &WizardFacts) -> WizardView {
    let path = state.path();
    let titles = ["准备证书/连接配置", "设置设备", "测试连接", "停止并恢复"];
    let mut steps = Vec::with_capacity(4);
    for index in 0..4 {
        let status = if state.finished || index < state.step {
            StepStatus::Done
        } else if index == state.step {
            if !state.paused && step_blocked(state, facts) {
                StepStatus::Blocked
            } else {
                StepStatus::Current
            }
        } else {
            StepStatus::Pending
        };
        let (lines, guidance, primary_label, primary_key) = step_content(state, facts, index);
        steps.push(WizardStepView {
            key: format!("wizard-{}-step-{}", path.id(), index + 1),
            index,
            title: titles[index],
            status,
            status_label: status.label(),
            lines,
            primary_label,
            primary_key,
            guidance,
        });
    }
    let can_next = state.can_next(facts);
    let footer_hint = if state.finished {
        "接入流程已完成，可以停止并恢复设备与主机。".into()
    } else if state.paused {
        "向导已暂停；退出后可从未完成步骤继续。".into()
    } else if can_next {
        "确认这一步完成后再进入下一步。".into()
    } else {
        steps
            .get(state.step)
            .and_then(|step| step.guidance.clone())
            .unwrap_or_else(|| "完成当前步骤后可继续。".into())
    };
    WizardView {
        path,
        mode_label: path.label(),
        goal_label: state.goal.label(),
        step_index: state.step,
        step_count: 4,
        paused: state.paused,
        finished: state.finished,
        can_next,
        can_back: state.step > 0 && !state.finished,
        steps,
        footer_hint,
        device_label: state.device.label(),
        sensitive_notice: SENSITIVE_NOTICE,
    }
}

fn step_blocked(state: &WizardState, facts: &WizardFacts) -> bool {
    match state.step {
        0 => !step1_ready(state, facts),
        1 => !step2_ready(state, facts),
        2 => {
            let test_ok = matches!(facts.test, TestState::Passed { .. })
                || state.test_completed == Some(true);
            match state.path() {
                WizardPath::WireGuard => !(facts.peer_online && test_ok),
                _ => !test_ok,
            }
        }
        3 => !facts.stopped_or_confirmed,
        _ => false,
    }
}

fn step_content(
    state: &WizardState,
    facts: &WizardFacts,
    index: usize,
) -> (Vec<String>, Option<String>, &'static str, String) {
    let path = state.path();
    let address = if facts.lan_ip.trim().is_empty() {
        "正在读取可用局域网地址".to_string()
    } else if path == WizardPath::Http {
        format!("{}:{}", facts.lan_ip, facts.proxy_port)
    } else {
        facts.lan_ip.clone()
    };
    match (path, index) {
        (WizardPath::Http, 0) => {
            let lines = vec![
                "在这一步把 ProxyBot 的证书安装到要调试的设备上，用于解密 HTTPS 内容。".into(),
                if facts.ca_available {
                    format!("打开应用内显示的证书页面安装证书：{}", facts.ca_page_url)
                } else {
                    "证书页面尚未就绪，请等待后台返回真实地址；此时不要扫码。".into()
                },
                "只安装公开证书；不要在设备之间传递任何私钥。".into(),
            ];
            let guidance = if step1_ready(state, facts) {
                None
            } else {
                Some("安装证书后才可继续；如二维码暂不可用，请稍后重试刷新。".into())
            };
            (lines, guidance, "这一步完成了", "wizard-primary".into())
        }
        (WizardPath::Http, 1) => {
            let lines = vec![
                format!(
                    "在{}的 Wi‑Fi / 系统代理设置中选择手动代理。",
                    state.device.label()
                ),
                format!(
                    "服务器：{}",
                    if facts.lan_ip.trim().is_empty() {
                        "等待局域网地址".into()
                    } else {
                        facts.lan_ip.clone()
                    }
                ),
                format!("端口：{}", facts.proxy_port),
                format!("完整地址：{address}"),
                "保持网关和 DNS 为自动；不需要安装 WireGuard 客户端，也不需要开启 VPN。".into(),
            ];
            let guidance = if step2_ready(state, facts) {
                None
            } else {
                Some("没有找到可用的局域网地址；请确认 Mac 已连接 Wi‑Fi 或网线。".into())
            };
            (lines, guidance, "这一步完成了", "wizard-primary".into())
        }
        (WizardPath::Http, 2) => {
            let lines = vec![
                "在设备上打开 http://example.com 和 https://example.com，然后回到这里测试。".into(),
                "只有真实观察到新请求时才会显示通过；仅看到 TLS 记录不代表 HTTPS 已解密。".into(),
                format!("当前测试结果：{}", facts.test.label()),
            ];
            let guidance = if let TestState::Failed { reason } = &facts.test {
                Some(format!(
                    "没有看到预期流量：{reason}。请检查代理是否生效、证书是否已信任，以及该 App 是否固定了证书。"
                ))
            } else if facts.test == TestState::NotRun {
                Some("点击“测试连接”，然后在设备上打开应用生成并显示的唯一测试地址。".into())
            } else if matches!(facts.test, TestState::Running { .. }) {
                Some("正在等待设备打开唯一测试地址；普通后台流量不会让测试通过。".into())
            } else if state.test_completed == Some(false) {
                Some("没有看到效果：请确认设备代理地址与端口正确、证书已信任，然后重试。".into())
            } else {
                None
            };
            (lines, guidance, "测试连接", "wizard-test-primary".into())
        }
        (WizardPath::Http, _) => {
            let lines = vec![
                "在设备的 Wi‑Fi / 系统代理设置中把 HTTP 代理改回“关闭/自动”。".into(),
                "在设备的受信任凭据中移除 ProxyBot 证书（iOS：描述文件与信任设置；Android：信任的凭据 → 用户）。".into(),
                "在首页点击“停止并恢复”，随后确认设备联网恢复。".into(),
                "若 Xiaomi/MIUI 仍走旧代理，请重启手机清除缓存代理。".into(),
            ];
            let guidance = if facts.stopped_or_confirmed {
                None
            } else {
                Some("请先停止并确认设备已恢复联网。".into())
            };
            (lines, guidance, "停止并恢复", "wizard-stop-primary".into())
        }
        (WizardPath::Gateway, 0) => {
            let lines = vec![
                "透明网关依赖应用内置的网关运行组件，无需你安装外部程序。".into(),
                if facts.gateway_runtime_ready {
                    "网关运行组件已就绪。".into()
                } else {
                    "网关运行组件尚未就绪；如显示需要修复安装，请先修复。".into()
                },
                if facts.gateway_authorized {
                    "后台服务已授权。".into()
                } else {
                    "点击“授权后台服务”，只在系统弹窗中确认；不需要打开终端。".into()
                },
                "如需解密 HTTPS，请先按证书页面在设备上安装并信任 ProxyBot 证书。".into(),
            ];
            let guidance = if step1_ready(state, facts) {
                None
            } else if !facts.gateway_runtime_ready {
                Some("安装不完整：需要先修复安装才能使用局域网透明网关。".into())
            } else if !facts.gateway_authorized {
                Some("需要授权后台服务后才能继续。".into())
            } else {
                Some("等待证书页面就绪后再继续。".into())
            };
            (lines, guidance, "这一步完成了", "wizard-primary".into())
        }
        (WizardPath::Gateway, 1) => {
            let lines = vec![
                format!(
                    "把设备的 Wi‑Fi IP 设为静态（同网段且未被占用的地址），路由器/网关填：{}",
                    if facts.lan_ip.trim().is_empty() {
                        "等待局域网地址".into()
                    } else {
                        facts.lan_ip.clone()
                    }
                ),
                "DNS 保持路由器/DHCP 下发的值；HTTP 代理设为关闭，VPN 也关闭。".into(),
                "手机侧无需 root/ADB，也不需要修改路由器。".into(),
                "测试后请记得把设备改回 DHCP/自动。".into(),
            ];
            let guidance = if step2_ready(state, facts) {
                None
            } else if facts.lan_ip.trim().is_empty() {
                Some("没有找到可用的局域网地址；请确认 Mac 和手机连接同一个 Wi‑Fi。".into())
            } else {
                Some("请先完成后台服务授权与网关组件就绪。".into())
            };
            (lines, guidance, "这一步完成了", "wizard-primary".into())
        }
        (WizardPath::Gateway, 2) => {
            let lines = vec![
                "在设备上打开 http://example.com 和 https://example.com，然后回到这里测试。".into(),
                "透明网关只记录网络层元数据；HTTPS 明文仅对信任了用户证书且未启用证书固定的 App 生效。".into(),
                "UDP/QUIC 可能不会被捕获；可尝试启用阻断 QUIC 让应用回退 TCP。".into(),
                format!("当前测试结果：{}", facts.test.label()),
            ];
            let guidance = if let TestState::Failed { reason } = &facts.test {
                Some(format!(
                    "没有看到预期流量：{reason}。请确认设备网关与 DNS 正确、证书已信任，并检查是否只有 UDP/QUIC 流量。"
                ))
            } else if facts.test == TestState::NotRun {
                Some("点击“测试连接”，然后在设备上打开应用显示的唯一测试地址。".into())
            } else if matches!(facts.test, TestState::Running { .. }) {
                Some("正在等待设备打开唯一测试地址；只比较流量总量不会让测试通过。".into())
            } else {
                None
            };
            (lines, guidance, "测试连接", "wizard-test-primary".into())
        }
        (WizardPath::Gateway, _) => {
            let lines = vec![
                "在首页点击“停止并恢复”，停止捕获并恢复主机网络状态。".into(),
                "在设备的 Wi‑Fi 设置中把 IP 设置改回 DHCP/自动，路由器/网关恢复自动。".into(),
                "移除设备上的 ProxyBot 证书；确认设备联网恢复正常。".into(),
                "若 Xiaomi/MIUI 仍走旧代理，请重启手机清除缓存。".into(),
            ];
            let guidance = if facts.stopped_or_confirmed {
                None
            } else {
                Some("请先停止并确认设备已恢复联网。".into())
            };
            (lines, guidance, "停止并恢复", "wizard-stop-primary".into())
        }
        (WizardPath::WireGuard, 0) => {
            let lines = vec![
                "应用会自动生成设备连接配置；无需你理解密钥操作。".into(),
                if facts.peer_config_ready && facts.peer_count > 0 {
                    "连接配置已就绪，可在下一步显示二维码。".into()
                } else {
                    "正在等待连接配置就绪；如长时间未就绪请重试。".into()
                },
                "一次性配置只显示一次；不要截图分享，也不要把私钥粘贴到日志或聊天中。".into(),
            ];
            let guidance = if step1_ready(state, facts) {
                None
            } else {
                Some("连接配置尚未就绪，请稍后重试。".into())
            };
            (lines, guidance, "这一步完成了", "wizard-primary".into())
        }
        (WizardPath::WireGuard, 1) => {
            let lines = vec![
                format!("在{}上安装 WireGuard 客户端，并导入应用显示的连接配置/二维码。", state.device.label()),
                "启用该 VPN 连接；此时设备与这台 Mac 不在同一网络也可以使用。".into(),
                "透明捕获只记录网络层元数据；HTTPS 明文需要设备信任 ProxyBot 证书且未启用证书固定。".into(),
                "UDP/QUIC 在本路径默认不会被解密或捕获。".into(),
            ];
            let guidance = if step2_ready(state, facts) {
                None
            } else {
                Some("还没有可用的连接配置；请返回上一步确认配置已生成。".into())
            };
            (lines, guidance, "这一步完成了", "wizard-primary".into())
        }
        (WizardPath::WireGuard, 2) => {
            let lines = vec![
                "在设备上启用 WireGuard 并打开 http://example.com，然后回到这里测试。".into(),
                format!(
                    "设备在线状态：{}",
                    if facts.peer_online {
                        "已在线上（由握手信息确认）"
                    } else {
                        "等待设备上线（握手信息未知）"
                    }
                ),
                format!("当前测试结果：{}", facts.test.label()),
            ];
            let guidance = if !facts.peer_online {
                Some(
                    "等待设备上线：请确认已导入配置并启用 VPN；握手未知时不会显示连接成功。".into(),
                )
            } else if let TestState::Failed { reason } = &facts.test {
                Some(format!(
                    "没有看到预期流量：{reason}。请确认 VPN 已启用，并检查是否只有 UDP/QUIC 流量。"
                ))
            } else if facts.test == TestState::NotRun {
                Some("点击“测试连接”，然后在设备上打开应用显示的唯一测试地址。".into())
            } else if matches!(facts.test, TestState::Running { .. }) {
                Some("正在等待设备打开唯一测试地址；握手在线不等于测试通过。".into())
            } else {
                None
            };
            (lines, guidance, "测试连接", "wizard-test-primary".into())
        }
        (WizardPath::WireGuard, _) => {
            let lines = vec![
                "在首页点击“停止并恢复”，应用会停止服务并撤销本次会话的连接。".into(),
                "在设备的 WireGuard 客户端中关闭该 VPN 连接。".into(),
                "确认设备联网恢复；一次性配置已清理。".into(),
            ];
            let guidance = if facts.stopped_or_confirmed {
                None
            } else {
                Some("请先停止并确认设备已关闭 VPN。".into())
            };
            (lines, guidance, "停止并恢复", "wizard-stop-primary".into())
        }
    }
}

/// Convenience: load persisted progress or start a new wizard for the selected
/// goal/mode. A persisted wizard for a different goal is not silently reused.
pub fn load_or_new(data_dir: &Path, goal: UserGoal, mode: AccessMode) -> WizardState {
    match WizardState::load(data_dir) {
        Some(state) if state.goal == goal && state.mode == mode && !state.finished => state,
        _ => WizardState::new(goal, mode),
    }
}

#[allow(dead_code)]
fn _path_is_send(_: PathBuf) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready_facts() -> WizardFacts {
        WizardFacts {
            snapshot_ready: true,
            lan_ip: "192.0.2.10".into(),
            proxy_port: 8088,
            ca_port: 8090,
            ca_page_url: "http://192.0.2.10:8090/ca".into(),
            ca_available: true,
            ca_certificate_present: true,
            gateway_supported: true,
            gateway_runtime_ready: true,
            gateway_authorized: true,
            gateway_running: true,
            gateway_health: "ok".into(),
            peer_count: 1,
            peer_config_ready: true,
            peer_online: true,
            test: TestState::Passed {
                observed_requests: 2,
            },
            recent_requests: 2,
            stopped_or_confirmed: false,
        }
    }

    fn advance_to_test(state: &mut WizardState, facts: &WizardFacts) {
        assert!(state.next(facts), "step 1 must advance when ready");
        assert!(state.next(facts), "step 2 must advance when ready");
        assert_eq!(state.step, 2);
    }

    #[test]
    fn each_mode_has_four_steps_with_concrete_copy() {
        for (goal, mode) in [
            (UserGoal::DebugWebRequests, AccessMode::HttpProxy),
            (UserGoal::WholeDevice, AccessMode::LanGateway),
            (UserGoal::CrossNetwork, AccessMode::WireGuard),
        ] {
            let state = WizardState::new(goal, mode);
            let view = build_view(&state, &ready_facts());
            assert_eq!(view.step_count, 4);
            assert_eq!(view.steps.len(), 4);
            assert_eq!(view.steps[0].title, "准备证书/连接配置");
            assert_eq!(view.steps[1].title, "设置设备");
            assert_eq!(view.steps[2].title, "测试连接");
            assert_eq!(view.steps[3].title, "停止并恢复");
            for step in &view.steps {
                assert!(!step.lines.is_empty(), "step {} has no copy", step.key);
                for line in &step.lines {
                    for forbidden in [
                        "sing-box",
                        "PROXYBOT_",
                        "LaunchDaemon",
                        "sudo",
                        "TUN/pf",
                        "doctor",
                        "lease",
                        "Setup",
                        "Gateway",
                        "Traffic",
                    ] {
                        assert!(
                            !line.contains(forbidden),
                            "wizard copy leaks {forbidden:?}: {line}"
                        );
                    }
                }
            }
            assert_eq!(
                view.steps[0].key,
                format!("wizard-{}-step-1", view.path.id())
            );
            assert!(view.sensitive_notice.contains("不会写入日志"));
        }
    }

    #[test]
    fn http_wizard_shows_real_address_and_requires_snapshot() {
        let state = WizardState::new(UserGoal::DebugWebRequests, AccessMode::HttpProxy);
        let mut facts = ready_facts();
        facts.snapshot_ready = false;
        facts.lan_ip.clear();
        assert!(!state.can_next(&facts));
        facts.snapshot_ready = true;
        facts.lan_ip = "192.0.2.10".into();
        assert!(state.can_next(&facts));
        let view = build_view(&state, &facts);
        let step2 = &view.steps[1];
        assert!(step2.lines.iter().any(|line| line.contains("192.0.2.10")));
        assert!(step2.lines.iter().any(|line| line.contains("8088")));
        assert!(
            step2
                .lines
                .iter()
                .any(|line| line.contains("192.0.2.10:8088"))
        );
    }

    #[test]
    fn gateway_requires_authorization_and_runtime_before_progress() {
        let mut state = WizardState::new(UserGoal::WholeDevice, AccessMode::LanGateway);
        let mut facts = ready_facts();
        facts.gateway_authorized = false;
        assert!(!state.can_next(&facts));
        let view = build_view(&state, &facts);
        assert_eq!(view.steps[0].status, StepStatus::Blocked);
        assert!(view.steps[0].guidance.as_ref().unwrap().contains("授权"));
        facts.gateway_authorized = true;
        assert!(state.can_next(&facts));

        let mut no_runtime = ready_facts();
        no_runtime.gateway_runtime_ready = false;
        let view = build_view(&state, &no_runtime);
        assert!(
            view.steps[0]
                .guidance
                .as_ref()
                .unwrap()
                .contains("修复安装")
        );
    }

    #[test]
    fn wireguard_waits_for_config_and_online_handshake() {
        let mut state = WizardState::new(UserGoal::CrossNetwork, AccessMode::WireGuard);
        let mut facts = ready_facts();
        facts.peer_config_ready = false;
        assert!(!state.can_next(&facts));
        facts = ready_facts();
        assert!(state.can_next(&facts));
        assert!(state.next(&facts));
        assert!(state.next(&facts));
        facts.peer_online = false;
        let view = build_view(&state, &facts);
        assert_eq!(view.steps[2].status, StepStatus::Blocked);
        assert!(
            view.steps[2]
                .guidance
                .as_ref()
                .unwrap()
                .contains("等待设备上线")
        );
    }

    #[test]
    fn test_step_needs_real_observed_traffic_or_explicit_failure_feedback() {
        let mut state = WizardState::new(UserGoal::DebugWebRequests, AccessMode::HttpProxy);
        let mut facts = ready_facts();
        advance_to_test(&mut state, &facts);
        facts.test = TestState::NotRun;
        assert!(!state.can_next(&facts));
        assert!(!state.next(&facts));
        let view = build_view(&state, &facts);
        assert_eq!(view.steps[2].status, StepStatus::Blocked);

        facts.test = TestState::Failed {
            reason: "没有观察到请求",
        };
        let view = build_view(&state, &facts);
        assert!(
            view.steps[2]
                .guidance
                .as_ref()
                .unwrap()
                .contains("检查代理")
        );
        // User answering "这一步完成了" after a failed test is accepted only through
        // explicit answer_test (the honest manual confirmation path).
        assert!(state.answer_test(true));
        assert!(state.can_next(&facts));
    }

    #[test]
    fn pause_resume_back_retry_and_finish() {
        let mut state = WizardState::new(UserGoal::DebugWebRequests, AccessMode::HttpProxy);
        let facts = ready_facts();
        assert!(state.pause());
        assert!(!state.next(&facts));
        assert!(state.resume());
        assert!(state.next(&facts));
        assert!(state.back());
        assert_eq!(state.step, 0);
        assert!(state.next(&facts));
        assert!(state.next(&facts));
        assert_eq!(state.step, 2);
        let mut not_run = ready_facts();
        not_run.test = TestState::NotRun;
        assert!(state.answer_test(false));
        assert_eq!(state.test_completed, Some(false));
        assert!(!state.can_next(&not_run));
        state.retry();
        assert_eq!(state.test_completed, None);
        assert!(!state.can_next(&not_run));
        let mut stop = ready_facts();
        stop.stopped_or_confirmed = true;
        assert!(state.next(&stop));
        assert_eq!(state.step, 3);
        assert!(state.next(&stop));
        assert!(state.finished);
        assert!(!state.back());
    }

    #[test]
    fn persisted_state_round_trips_without_secrets_and_rejects_unknown_mode() {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-wizard-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut state = WizardState::new(UserGoal::CrossNetwork, AccessMode::WireGuard);
        state.step = 2;
        state.device = DeviceKind::Ios;
        state.paused = true;
        state.save(&dir).unwrap();
        let loaded = WizardState::load(&dir).unwrap();
        assert_eq!(loaded, state);
        let raw = std::fs::read_to_string(dir.join(WIZARD_FILE)).unwrap();
        for secret in [
            "PrivateKey",
            "preshared",
            "BEGIN CERTIFICATE",
            "ca.key",
            "qr",
            "token",
        ] {
            assert!(!raw.contains(secret), "persisted wizard leaked {secret}");
        }
        std::fs::write(
            dir.join(WIZARD_FILE),
            "{\"goal\":\"debug-web\",\"mode\":\"unknown\"}",
        )
        .unwrap();
        assert!(WizardState::load(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persisted_progress_for_other_goal_is_not_reused() {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-wizard-reuse-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let state = WizardState::new(UserGoal::DebugWebRequests, AccessMode::HttpProxy);
        state.save(&dir).unwrap();
        let resumed = load_or_new(&dir, UserGoal::DebugWebRequests, AccessMode::HttpProxy);
        assert_eq!(resumed.goal, state.goal);
        let fresh = load_or_new(&dir, UserGoal::CrossNetwork, AccessMode::WireGuard);
        assert_eq!(fresh.goal, UserGoal::CrossNetwork);
        assert_eq!(fresh.step, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn device_specific_copy_covers_android_ios_macos_windows_and_miui_cache() {
        for device in DeviceKind::ALL {
            let mut state = WizardState::new(UserGoal::DebugWebRequests, AccessMode::HttpProxy);
            state.set_device(device);
            let view = build_view(&state, &ready_facts());
            assert!(
                view.steps[1]
                    .lines
                    .iter()
                    .any(|line| line.contains(device.label()))
            );
            let cleanup = view.steps[3].lines.join("\n");
            assert!(cleanup.contains("关闭/自动"));
            assert!(cleanup.contains("MIUI"));
        }
    }
}
