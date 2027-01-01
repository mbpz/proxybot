//! In-app getting-started guide model.
//!
//! The guide reads only real, already-redacted shell state: setup ports/LAN hint,
//! CA page URL, connection and gateway summaries. It never invents an address or
//! claims a listener exists when the backend reported none.

use crate::app::{AppState, SnapshotState};
use crate::ca_qr::{PHONE_WIFI_ONLY_NOTE, PublicCaQrModel};
use crate::lan::usable_lan_ip;

pub const WIFI_ONLY_GATEWAY_NOTE: &str = "普通网关只支持 Wi‑Fi-only 的 SingBox 透明网关：Xiaomi/MIUI Android 13 实测需进入 Wi‑Fi 详情 → IP 设置 → 静态，填同网段且未被占用的手机 IP、路由器/网关设为 Mac 的 LAN IP、DNS=原路由器/DHCP 下发的值，HTTP 代理设为关闭、VPN=关闭；测试后改回 DHCP/自动并确认联网恢复。手机侧无需 root/ADB 或改路由器。需要 macOS root/TUN/pf 与用户自行安装的 GPL-3.0 sing-box（with_gvisor，ProxyBot 不捆绑/不分发）；Desktop 不自提权。条件未知/不满足时必须回退 HTTP 代理，不能声称网关已就绪。";
pub const WIREGUARD_ADVANCED_NOTE: &str = "WireGuard 仅作为明确的高级/开发者 opt-in：需要手机安装 WireGuard 客户端、导入 peer 配置/QR 并启用 VPN；不能仅靠手机 Wi‑Fi 网关或 HTTP 代理设置完成，不属于普通 Wi‑Fi-only 网关主流程。";

/// Everything the guide renders dynamically. Pure data so it can be unit-tested
/// without a running window or backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideModel {
    pub snapshot_ready: bool,
    pub platform: String,
    pub lan_ip: String,
    pub lan_available: bool,
    pub proxy_port: u16,
    pub proxy_endpoint: String,
    pub ca_port: u16,
    pub ca_page_url: String,
    pub ca_page_available: bool,
    pub ca_url: String,
    pub web_url: String,
    pub public_ca: PublicCaQrModel,
    pub profile_label: String,
    pub connection: String,
    pub gateway_supported: bool,
    pub gateway_transport: String,
    pub gateway_state: String,
    pub gateway_health: String,
    pub gateway_endpoint: String,
    pub gateway_peers: usize,
    pub gateway_summary: String,
}

impl GuideModel {
    pub fn from_state(state: &AppState) -> Self {
        let snapshot_view = match &state.snapshot {
            SnapshotState::Ready(snapshot) => Some(snapshot.as_ref()),
            _ => None,
        };
        let d5_setup = state.d5_setup.model();
        // SetupPage's initial placeholder has proxy_port == 0; once a real
        // Setup response arrives, it is authoritative even when LAN is empty
        // (for example a host with only TUN/VPN interfaces).
        let setup_loaded = d5_setup.proxy_port != 0;

        let (platform, raw_lan_ip, proxy_port, ca_port, web_port, gateway_supported) =
            if setup_loaded {
                (
                    d5_setup.platform.clone(),
                    d5_setup.lan_ip.clone(),
                    d5_setup.proxy_port,
                    d5_setup.ca_port,
                    d5_setup.web_port,
                    d5_setup.gateway_supported,
                )
            } else if let Some(snapshot) = snapshot_view {
                let setup = &snapshot.setup;
                (
                    setup.platform.clone(),
                    setup.lan_hint.clone(),
                    setup.proxy_port,
                    setup.ca_port,
                    setup.web_port,
                    cfg!(target_os = "macos"),
                )
            } else {
                (
                    std::env::consts::OS.to_string(),
                    String::new(),
                    state.config.proxy_port,
                    state.config.ca_port,
                    state.config.web_port,
                    cfg!(target_os = "macos"),
                )
            };

        let lan_ip = usable_lan_ip(&raw_lan_ip).unwrap_or_default();
        let lan_available = !lan_ip.is_empty();
        let snapshot_ready = snapshot_view.is_some() || setup_loaded;
        // QR/public CA URLs must come from the backend's real bound SetupInfo
        // (MIN-65), never from a local port-only reconstruction.
        let public_ca = if setup_loaded {
            PublicCaQrModel::from_setup_fields(
                &raw_lan_ip,
                ca_port,
                &d5_setup.ca_url,
                &d5_setup.ca_page_url,
            )
        } else if !snapshot_ready {
            PublicCaQrModel::unavailable(
                ca_port,
                "正在读取后台设置；等待后端真实绑定的公开 CA 页面 URL",
            )
        } else if !lan_available {
            PublicCaQrModel::unavailable(
                ca_port,
                "未检测到可用局域网地址；请连接 Wi-Fi/以太网或设置 PROXYBOT_LAN_IP 后重启应用",
            )
        } else if ca_port == 0 {
            PublicCaQrModel::unavailable(
                0,
                "公开 CA 页面未监听/未由后端真实绑定（ca_port=0）；等待 Setup 报告可用 CA 端口后再扫码",
            )
        } else {
            PublicCaQrModel::unavailable(
                ca_port,
                "等待 Setup 返回后端真实绑定的公开 CA 页面 URL；请打开 Setup/使用指南刷新",
            )
        };
        let ca_url = public_ca.ca_url.clone();
        let ca_page_url = public_ca.ca_page_url.clone();
        let ca_page_available = public_ca.available;
        let proxy_endpoint = if lan_available {
            format!("{lan_ip}:{proxy_port}")
        } else if snapshot_ready {
            format!("未检测到可用局域网地址（端口 {proxy_port}）")
        } else {
            format!("本机端口 {proxy_port}（局域网 IP 读取中）")
        };
        let web_url = if web_port > 0 && lan_available {
            format!("http://{lan_ip}:{web_port}")
        } else {
            String::new()
        };

        let d5_gateway = state.d5_gateway.model();
        let snapshot_gateway = snapshot_view.map(|snapshot| &snapshot.gateway);
        let gateway_transport = snapshot_gateway
            .map(|gateway| gateway.transport.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| d5_gateway.transport_label.clone());
        let gateway_state = snapshot_gateway
            .map(|gateway| gateway.state.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| d5_gateway.health_label.clone());
        let gateway_health = d5_gateway.health_label.clone();
        let gateway_endpoint = d5_gateway
            .listen_endpoint
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "未监听/未知".into());
        let setup_peer_count = state.d5_setup.peers().len();
        let gateway_peers = if setup_peer_count > 0 {
            setup_peer_count
        } else if let Some(gateway) = snapshot_gateway {
            if gateway.active_peers > 0 {
                gateway.active_peers as usize
            } else {
                d5_gateway.peers.len()
            }
        } else {
            d5_gateway.peers.len()
        };
        let gateway_summary = format!(
            "{} · state={} · health={} · endpoint={} · peers={}",
            gateway_transport, gateway_state, gateway_health, gateway_endpoint, gateway_peers
        );
        let profile_label = snapshot_view
            .map(|snapshot| snapshot.profile.label.clone())
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "未加载".into());

        Self {
            snapshot_ready,
            platform,
            lan_ip,
            lan_available,
            proxy_port,
            proxy_endpoint,
            ca_port,
            ca_page_url,
            ca_page_available,
            ca_url,
            web_url,
            public_ca,
            profile_label,
            connection: state.connection.label().to_string(),
            gateway_supported,
            gateway_transport,
            gateway_state,
            gateway_health,
            gateway_endpoint,
            gateway_peers,
            gateway_summary,
        }
    }

    /// One-line live HTTP proxy target for the guide.
    pub fn proxy_line(&self) -> String {
        if !self.lan_available {
            if !self.snapshot_ready {
                format!("HTTP 代理：正在读取局域网 IP（端口 {}）", self.proxy_port)
            } else {
                format!(
                    "HTTP 代理：未检测到可用局域网地址（端口 {}）；请连接 Wi-Fi/以太网（TUN/VPN/回环地址不会作为手机地址），或设置 PROXYBOT_LAN_IP=<本机局域网 IP> 后重启应用。",
                    self.proxy_port
                )
            }
        } else {
            format!(
                "HTTP 代理：{}（局域网 IP {} · 端口 {}）；{}",
                self.proxy_endpoint, self.lan_ip, self.proxy_port, PHONE_WIFI_ONLY_NOTE
            )
        }
    }

    /// Compact live proxy target used by the first-open prompt.
    pub fn proxy_prompt_line(&self) -> String {
        if self.lan_available {
            format!("HTTP 代理 {}", self.proxy_endpoint)
        } else if self.snapshot_ready {
            format!(
                "HTTP 代理 未检测到可用局域网 IP（端口 {}）",
                self.proxy_port
            )
        } else {
            format!("HTTP 代理 读取中（端口 {}）", self.proxy_port)
        }
    }

    /// One-line host identity for the compact beginner guide.
    pub fn quick_host_line(&self) -> String {
        if self.lan_available {
            format!(
                "HTTP 代理：{} · 主机地址：{}（端口 {}）",
                self.proxy_endpoint, self.lan_ip, self.proxy_port
            )
        } else if self.snapshot_ready {
            format!(
                "未检测到可用局域网地址；请连接 Wi-Fi 或以太网（当前代理端口 {}）",
                self.proxy_port
            )
        } else {
            format!("正在读取主机地址（代理端口 {}）", self.proxy_port)
        }
    }

    /// Short CA status used by the first screen; technical binding details stay
    /// in Setup and the diagnostic views.
    pub fn quick_ca_line(&self) -> String {
        if self.public_ca.available {
            format!(
                "公开 CA 页面：{}（手机扫码后下载 ca.crt 并手动信任）",
                self.public_ca.ca_page_url
            )
        } else {
            self.ca_prompt_line()
        }
    }

    /// The default path for a new user: five complete actions with no backend
    /// terminology. Addresses and availability still come from live state.
    pub fn quick_http_steps(&self) -> Vec<String> {
        let start = format!(
            "① 启动主机：保持 ProxyBot 打开，让客户端和这台 Mac 连接同一个 Wi‑Fi。{}",
            self.quick_host_line()
        );
        let ca = if self.public_ca.available {
            "② 安装 CA（只在需要查看 HTTPS 时做）：用手机扫描下方二维码，下载 ca.crt，再按系统提示安装并信任。Android 安装为 CA 证书；iPhone 安装描述文件后，还要在“证书信任设置”中开启完全信任。".into()
        } else {
            format!(
                "② 安装 CA（只在需要查看 HTTPS 时做）：公开 CA 二维码暂不可用（{}）。请到 Setup 查看或导出公开证书；只传 ca.crt，绝不传 ca.key。",
                self.public_ca.unavailable_reason
            )
        };
        let proxy = if self.lan_available {
            format!(
                "③ 设置 HTTP 代理：在客户端当前 Wi‑Fi 的代理设置中选择“手动”，服务器填 {}，端口填 {}。IP、路由器和 DNS 都保持自动，VPN 关闭。",
                self.lan_ip, self.proxy_port
            )
        } else if self.snapshot_ready {
            "③ 设置 HTTP 代理：先连接可用的 Wi‑Fi 或以太网，让主机界面显示局域网地址后再填写；不要把 TUN、VPN 或回环地址填给客户端。".into()
        } else {
            "③ 设置 HTTP 代理：等待主机地址读取完成，再填写界面显示的主机 IP 和端口。".into()
        };
        vec![
            start,
            ca,
            proxy,
            "④ 验证：在客户端打开 https://example.com，在 Traffic 中看到 example.com 就表示代理成功。TLS 失败时先检查 CA 是否被信任、应用是否固定证书。".into(),
            "⑤ 停止：把客户端 HTTP 代理改回“关闭/无”，然后停止 ProxyBot。以后不再检查 HTTPS 时，再删除客户端上的 ProxyBot Local CA。".into(),
        ]
    }

    /// Gateway is deliberately conditional. These lines explain the user
    /// outcome first and keep current runtime prerequisites visible without
    /// exposing counters, leases or doctor check identifiers.
    pub fn quick_gateway_steps(&self) -> Vec<String> {
        let host = if self.lan_available {
            format!("Mac 当前局域网地址是 {}。", self.lan_ip)
        } else {
            "主机尚未检测到可用局域网地址。".into()
        };
        vec![
            "① 先确认需要：只有 HTTP 代理没有任何记录、App 不读取系统代理，或需要观察整台测试设备时才用 Gateway；HTTP 代理已经能收到请求时不用切换。".into(),
            format!(
                "② 启动网关：普通 Gateway 当前只支持 macOS Beta，需要管理员权限，并要求操作员另装外部 sing-box；Desktop 尚未内置该组件。{host}"
            ),
            "③ 设置客户端：关闭 HTTP 代理和 VPN，把 IPv4 改为手动；IP 填同网段未使用地址，路由器/默认网关填 Mac 的主机地址，DNS 继续填原路由器 DNS。".into(),
            "④ 验证并恢复：打开 https://example.com，在 Gateway/Traffic 页面确认状态；测试后把客户端 IPv4 改回“自动/DHCP”，再停止主机 Gateway。当前只检查 IPv4 TCP 80/443 的 HTTP/HTTPS，其他流量不保证可查看。".into(),
        ]
    }

    fn ca_fallback_tail(&self) -> String {
        "临时仍可在 Setup 的 CA 卡片点“显示 CA 证书”/“复制 CA 证书”，用隔空投送或系统文件传到手机；只传公开 CA 证书（ca.crt），绝不要传 ca.key/私钥。".into()
    }

    /// Public CA QR state. QR payload is always the backend-bound public CA
    /// page URL (never a direct /ca.crt link) and the flow is scan -> open page
    /// -> download ca.crt -> manual install.
    pub fn ca_page_line(&self) -> String {
        if self.public_ca.available {
            format!(
                "公开 CA 二维码：手机扫码先打开公开 CA 页面 {} → 点击下载 ca.crt → 手动安装",
                self.public_ca.ca_page_url
            )
        } else if !self.snapshot_ready {
            format!(
                "公开 CA 二维码：正在读取后台设置（ca_port={}）；等待后端真实绑定的公开 CA 页面 URL",
                self.ca_port
            )
        } else {
            format!(
                "公开 CA 二维码暂不可用：{}；{}",
                self.public_ca.unavailable_reason,
                self.ca_fallback_tail()
            )
        }
    }

    pub fn ca_prompt_line(&self) -> String {
        if self.public_ca.available {
            self.ca_page_line()
        } else if self.snapshot_ready
            && self
                .public_ca
                .unavailable_reason
                .contains("等待 Setup 返回后端真实绑定")
        {
            "公开 CA 二维码：打开 Setup/使用指南查看；扫码先打开公开 CA 页面 → 下载 ca.crt → 手动安装"
                .into()
        } else {
            self.ca_page_line()
        }
    }

    pub fn gateway_line(&self) -> String {
        format!("Gateway：{}", self.gateway_summary)
    }

    pub fn ca_install_step(&self) -> String {
        if self.public_ca.available {
            format!(
                "① 公开 CA：在应用内 Setup 或本使用指南查看【公开 CA 二维码】，用手机相机/浏览器扫码先打开公开 CA 页面（也可在设备浏览器打开 {}），在页面点击下载公开 CA 证书（ca.crt）→ 在手机上手动安装并信任（iOS：设置 → 通用 → 关于本机 → 证书信任设置；Android（Xiaomi/MIUI Android 13 实测路径：设置 → 安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书；其他厂商菜单可能不同），作为用户 CA）。二维码只编码后端真实绑定的公开 CA 页面地址，不包含也不要求分享 ca.key/私钥。",
                self.public_ca.ca_page_url
            )
        } else if !self.snapshot_ready {
            format!(
                "① 公开 CA：正在读取后台设置，等待后端真实绑定的公开 CA 页面 URL；当前公开 CA 二维码暂不可用（CA 页面未监听/未绑定，ca_port={}）。请打开 Setup/使用指南刷新；{}",
                self.ca_port,
                self.ca_fallback_tail()
            )
        } else {
            format!(
                "① 公开 CA：公开 CA 二维码暂不可用（{}）；请先修复局域网地址并让后端真实绑定 CA 下载页，再扫码先打开公开 CA 页面 → 点击下载 ca.crt → 手动安装。{}",
                self.public_ca.unavailable_reason,
                self.ca_fallback_tail()
            )
        }
    }

    pub fn proxy_step(&self) -> String {
        if !self.lan_available {
            if !self.snapshot_ready {
                format!(
                    "② 设置手机 Wi‑Fi（手机只通过 Wi‑Fi 设置接入）：等待后台快照读取局域网 IP/端口（当前端口 {}）；加载后此处会显示真实地址。",
                    self.proxy_port
                )
            } else {
                format!(
                    "② 设置手机 Wi‑Fi（手机只通过 Wi‑Fi 设置接入）：未检测到可用局域网地址（不会使用 TUN/VPN 或回环地址）；请确认 Wi-Fi/以太网已连接并拥有私网 IPv4，或设置 PROXYBOT_LAN_IP=<本机局域网 IP> 后重启（端口 {}）。",
                    self.proxy_port
                )
            }
        } else {
            format!(
                "② 设置手机 Wi‑Fi（手机只通过 Wi‑Fi 设置接入）：同一 Wi‑Fi 下，Wi‑Fi → HTTP 代理 → 手动，服务器填 {}，端口填 {}（完整地址：{}）；保持路由/DNS 为自动，不需要安装 WireGuard 客户端，也不需要手机 VPN。",
                self.lan_ip, self.proxy_port, self.proxy_endpoint
            )
        }
    }

    pub fn verify_step(&self) -> String {
        "③ 验证：在手机打开 http://example.com 和 https://example.com，确认 Traffic 出现请求；仅有 TLS/SNI 记录不代表 HTTPS 已解密，证书固定应用会拒绝拦截；不要在未授权设备上使用。".into()
    }

    pub fn cleanup_step(&self) -> String {
        "④ 清理并恢复：在手机 Wi‑Fi 设置把 HTTP 代理改回“关闭/自动”；在 信任的凭据 → 用户 中移除 “ProxyBot Local CA”（iOS 在描述文件与信任设置中移除）；在 Mac 停止捕获或退出 ProxyBot；若 Xiaomi/MIUI 仍走旧代理（仅切换 Wi‑Fi 可能无效），重启手机清除缓存代理并确认联网恢复；不需要卸载 VPN 或 WireGuard 客户端。".into()
    }

    pub fn wifi_only_gateway_steps(&self) -> Vec<String> {
        let mac_lan = if self.lan_available {
            format!("{}（当前 Mac LAN IP）", self.lan_ip)
        } else {
            "未检测到可用局域网地址（先修复 Wi-Fi/以太网，或设置 PROXYBOT_LAN_IP）".into()
        };
        vec![
            "① 公开 CA：使用应用内 Setup 或本使用指南显示的【公开 CA 二维码】，手机扫码先打开公开 CA 页面 → 点击下载 ca.crt → 在手机上手动安装并信任；证书流程与普通 HTTP 代理完全相同。".into(),
            format!(
                "② 设置手机 Wi‑Fi（手机只通过 Wi‑Fi 设置接入）：Xiaomi/MIUI Android 13 实测进入 Wi‑Fi 详情 → IP 设置 → 静态，填写同网段且未被占用的手机 IP、把“路由器/网关”设为 {}、DNS 填原路由器/DHCP 下发的值，HTTP 代理设为“关闭”，VPN 也关闭（其他 Android 菜单可能不同）；手机侧无需 root/ADB，也不需要改路由器；不需要 WireGuard 客户端，也不需要手机 VPN。前提必须如实满足：仅 macOS；需要 root/管理员权限、TUN/pf，以及用户自行安装且未修改的外部 GPL-3.0 sing-box（with_gvisor 基线）；ProxyBot 不下载、不捆绑、不分发 sing-box；Desktop 不自提权。在 Gateway 页的普通 Wi‑Fi-only 网关卡片确认前提与可用性状态；使用“启动 SingBox Beta（确认）”/“停止 SingBox Beta（确认）”；只有后端明确报告可用且前置检查通过才视为就绪；缺少 root、外部 sing-box、TUN/pf、host-wide lease、本地 capture proxy 或状态未知/错误时不要继续，改用第 1 节 HTTP 代理 + 公开 CA 二维码（无需 root/sing-box）。",
                mac_lan
            ),
            "③ 验证：在手机打开 http://example.com 和 https://example.com，确认 Traffic 出现请求；仅有 TLS/SNI 记录不代表 HTTPS 已解密，证书固定应用会拒绝拦截；未信任 CA 前 HTTPS 不会成功，不要绕过安全警告。".into(),
            "④ 清理并恢复：停止 Gateway 或退出应用后，在手机 Wi‑Fi 设置把 IP 设置改回 DHCP/自动，把“路由器/网关”恢复自动、HTTP 代理保持关闭/自动，并确认联网恢复；移除 “ProxyBot Local CA”（信任的凭据 → 用户）；若 Xiaomi/MIUI 仍走旧代理（仅切换 Wi‑Fi 可能无效），重启手机清除缓存代理后再确认，并检查 Traffic/Gateway 真实状态；Gateway 仍为 Beta。".into(),
        ]
    }

    pub fn advanced_wireguard_steps(&self) -> Vec<String> {
        vec![
            "① 明确 opt-in：WireGuard 是高级/开发者用的 VPN RC，不是普通 Wi‑Fi-only 网关路径；手机必须安装 WireGuard 客户端、导入 peer 配置/QR 并启用 VPN；只改手机 Wi‑Fi 网关或 HTTP 代理无法完成 WireGuard 握手。".into(),
            "② 权限：WireGuard RC opt-in 不需要管理员权限（无需 root/TUN/pf/sing-box），但仍需要手机 WireGuard 客户端/VPN；普通用户请使用第 1/2 节。".into(),
            "③ 高级入口：仅面向明确选择的高级/开发者；Setup 的 WireGuard peers 与 Gateway 页高级/开发者卡片属于 opt-in 控件，不要把它们当作普通网关主路径。".into(),
            "④ 停止/恢复：如已启用，停止 WireGuard 并在设备关闭 WireGuard VPN/恢复 Wi‑Fi 设置；退出应用并确认 Gateway 页面状态。".into(),
            "限制：Gateway 仍为 Beta，无 GA/默认切换；物理 iPhone/Android/桌面 WireGuard 验收矩阵未完成，不声称真机验收；普通 Wi‑Fi-only 网关只支持第 2 节 SingBox 透明网关（需 root/TUN/pf + 外部 sing-box）或第 1 节 HTTP 代理；WireGuard 仅作为高级/开发者 opt-in，需要客户端/VPN，不能只靠 Wi‑Fi 设置接入。".into(),
        ]
    }

    /// Android HTTPS / user-CA guidance. Kept separate from the compact
    /// first-open prompt so core steps stay visible.
    pub fn android_ca_note(&self) -> String {
        "Android HTTPS / 用户 CA 说明：在应用内 Setup/使用指南查看【公开 CA 二维码】，手机扫码先打开公开 CA 页面并点击下载 ca.crt，再手动安装。ProxyBot CA 以“用户 CA”安装（无需 root；当前 Preview 不会自动安装为系统根 CA）。Xiaomi/MIUI Android 13 实测安装路径：设置 → 安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书（其他厂商菜单可能不同）；在 受信任的凭据 → 用户 中确认可见“ProxyBot Local CA”。用户 CA 只对愿意信任它的客户端生效：支持用户 CA 的应用（如 Chrome）可正常完成 HTTPS 抓包；小米/MIUI 自带浏览器、部分 OEM 浏览器、系统工具或无参数 curl、以及证书固定（pinning）App 仍可能提示“并非来自可信的授权中心”、告警、失败，或只在 Traffic 留下 TLS 尝试；这不等同于 CA 未安装。`curl --cacert <ca.crt>` 仅用于排查单个请求的 TLS 验证（例如 http=200、ssl_verify=0），不代表浏览器/系统信任库已信任；系统 curl 无参数退出 60 是常见现象。不要关闭或忽略安全警告，也不要 root 手机；应用仍告警时请改用支持用户 CA 的客户端或 passthrough。清理：在 信任的凭据 → 用户 中移除 “ProxyBot Local CA”，并在设备 Wi-Fi 将 HTTP 代理恢复为“关闭/自动”，再停止/退出 Mac 上的 ProxyBot。MIUI 旧代理缓存：若设回“无/关闭”后系统仍走旧代理（仅切换 Wi-Fi 可能无效），请重启手机清除缓存代理并确认网络恢复。".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppConfig;
    use crate::bridge::{
        AppSnapshot, BridgeConfig, GatewaySummary, MockEngineBackend, ProfileSummary, SetupSummary,
    };
    use crate::redaction::RedactedText;
    use proxybot_core::SetupInfo;

    fn config() -> AppConfig {
        AppConfig {
            bridge: BridgeConfig::default().with_heartbeat_ms(0),
            data_dir: std::env::temp_dir().join("proxybot-guide-model-test"),
            proxy_port: 8088,
            transparent_port: 8089,
            web_port: 0,
            ca_port: 0,
            bind_lan: true,
            auto_exit_ms: None,
            status_file: None,
            initial_route: crate::navigation::NavRoute::Traffic,
            traffic_page_limit: 200,
        }
    }

    fn state() -> AppState {
        AppState::with_backend(config(), MockEngineBackend::new(0))
    }

    fn snapshot(lan_hint: &str, proxy_port: u16, ca_port: u16) -> AppSnapshot {
        AppSnapshot {
            revision: 1,
            captured_at_ms: 1,
            profile: ProfileSummary {
                label: "profile".into(),
                ownership: "lease".into(),
                schema_generation: 1,
                schema_min_reader: 1,
                schema_max_writer: 1,
                path: "/tmp/profile".into(),
                ca_fingerprint_sha256: String::new(),
                notices: Vec::new(),
            },
            traffic: Vec::new(),
            sources: Vec::new(),
            devices: Vec::new(),
            gateway: GatewaySummary {
                state: "stopped".into(),
                transport: "wireguard".into(),
                active_peers: 0,
                detail: RedactedText::from_trusted_safe("gateway detail"),
            },
            setup: SetupSummary {
                platform: "macos".into(),
                proxy_port,
                transparent_port: 8089,
                web_port: 0,
                ca_port,
                lan_hint: lan_hint.into(),
            },
            capabilities: vec!["proxy".into()],
        }
    }

    #[test]
    fn loading_state_never_invents_lan_ip_or_ca_page_url() {
        let state = state();
        let guide = GuideModel::from_state(&state);
        assert!(!guide.snapshot_ready);
        assert!(guide.lan_ip.is_empty());
        assert!(!guide.ca_page_available);
        assert!(guide.ca_page_url.is_empty());
        assert!(guide.proxy_line().contains("正在读取"));
        assert!(guide.ca_page_line().contains("正在读取"));
        assert!(guide.proxy_step().contains("等待后台快照"));
        let step = guide.ca_install_step();
        assert!(step.contains("未监听"));
        assert!(step.contains("隔空投送"));
        assert!(step.contains("系统文件"));
        assert!(step.contains("只传公开 CA 证书（ca.crt）"));
        assert!(step.contains("绝不要传 ca.key"));
    }

    #[test]
    fn snapshot_shows_lan_proxy_but_does_not_fabricate_public_ca_url() {
        let mut state = state();
        state.snapshot = SnapshotState::Ready(Box::new(snapshot("192.0.2.10", 18088, 18090)));
        let guide = GuideModel::from_state(&state);
        assert!(guide.snapshot_ready);
        assert_eq!(guide.lan_ip, "192.0.2.10");
        assert_eq!(guide.proxy_port, 18088);
        assert_eq!(guide.proxy_endpoint, "192.0.2.10:18088");
        assert!(!guide.ca_page_available);
        assert!(guide.ca_page_url.is_empty());
        assert!(guide.public_ca.qr_payload.is_empty());
        assert!(guide.ca_page_line().contains("等待 Setup 返回后端真实绑定"));
        assert!(guide.proxy_step().contains("192.0.2.10"));
        assert!(guide.proxy_step().contains("18088"));
        assert!(
            guide
                .proxy_step()
                .contains("不需要安装 WireGuard 客户端，也不需要手机 VPN")
        );
        assert!(guide.gateway_line().contains("wireguard"));
        assert!(guide.gateway_line().contains("stopped"));
        assert_eq!(guide.profile_label, "profile");
    }

    #[test]
    fn zero_ca_port_is_reported_as_not_listening_not_a_fake_url() {
        let mut state = state();
        state.snapshot = SnapshotState::Ready(Box::new(snapshot("192.168.3.207", 8088, 0)));
        let guide = GuideModel::from_state(&state);
        assert_eq!(guide.proxy_endpoint, "192.168.3.207:8088");
        assert!(!guide.ca_page_available);
        assert!(guide.ca_page_url.is_empty());
        assert!(!guide.ca_page_line().contains("http://192.168.3.207:0"));
        assert!(guide.ca_page_line().contains("未监听"));
        let step = guide.ca_install_step();
        assert!(step.contains("显示 CA 证书"));
        assert!(step.contains("复制 CA 证书"));
        assert!(step.contains("隔空投送"));
        assert!(step.contains("系统文件"));
        assert!(step.contains("只传公开 CA 证书（ca.crt）"));
        assert!(step.contains("绝不要传 ca.key"));
        let status = guide.ca_page_line();
        assert!(status.contains("未监听"));
        assert!(status.contains("隔空投送"));
        assert!(status.contains("系统文件"));
        assert!(status.contains("只传公开 CA 证书（ca.crt）"));
        assert!(status.contains("绝不要传 ca.key"));
        assert!(!step.contains(":0/"));
    }

    #[test]
    fn loaded_setup_overrides_ports_ca_page_and_gateway_status() {
        let mut state = state();
        state.snapshot = SnapshotState::Ready(Box::new(snapshot("192.0.2.1", 8088, 0)));
        state.d5_setup.apply_setup(&SetupInfo {
            platform: "macos".into(),
            data_dir: "/tmp/unused".into(),
            passthrough_path: "/tmp/unused/passthrough.txt".into(),
            gateway_supported: true,
            lan_ip: "192.168.3.207".into(),
            quic_policy: "block".into(),
            proxy_port: 18088,
            transparent_port: 18089,
            web_port: 18899,
            ca_port: 18090,
            ca_url: "http://192.168.3.207:18090/ca.crt".into(),
            ca_page_url: "http://192.168.3.207:18090/".into(),
            gateway_active: true,
        });
        let guide = GuideModel::from_state(&state);
        assert_eq!(guide.proxy_endpoint, "192.168.3.207:18088");
        assert_eq!(guide.ca_page_url, "http://192.168.3.207:18090/");
        assert_eq!(guide.ca_url, "http://192.168.3.207:18090/ca.crt");
        assert!(guide.public_ca.available);
        assert_eq!(guide.public_ca.qr_payload, "http://192.168.3.207:18090/");
        assert!(!guide.public_ca.qr_payload.contains("/ca.crt"));
        assert_eq!(guide.web_url, "http://192.168.3.207:18899");
        assert!(
            guide
                .ca_install_step()
                .contains("http://192.168.3.207:18090/")
        );
        assert!(guide.ca_install_step().contains("扫码先打开公开 CA 页面"));
        assert!(guide.ca_page_line().contains("公开 CA 二维码"));
        assert!(guide.gateway_line().contains("wireguard"));
        assert!(guide.gateway_line().contains("peers=0"));
    }

    #[test]
    fn tun_benchmark_address_is_rejected_with_honest_no_lan_fallback() {
        let mut state = state();
        state.snapshot = SnapshotState::Ready(Box::new(snapshot("198.18.0.1", 8088, 18090)));
        let guide = GuideModel::from_state(&state);
        assert!(guide.snapshot_ready);
        assert!(!guide.lan_available);
        assert!(guide.lan_ip.is_empty());
        assert_eq!(guide.proxy_endpoint, "未检测到可用局域网地址（端口 8088）");
        assert!(!guide.ca_page_available);
        assert!(guide.ca_page_url.is_empty());
        assert!(guide.proxy_line().contains("未检测到可用局域网地址"));
        assert!(!guide.proxy_line().contains("198.18.0.1"));
        assert!(guide.proxy_prompt_line().contains("未检测到可用局域网 IP"));
        assert!(guide.ca_page_line().contains("未检测到可用局域网地址"));
        assert!(!guide.ca_page_line().contains("198.18.0.1"));
        assert!(guide.ca_page_line().contains("隔空投送"));
        assert!(guide.proxy_step().contains("PROXYBOT_LAN_IP"));
        assert!(!guide.ca_install_step().contains("198.18.0.1"));
        assert!(guide.ca_install_step().contains("隔空投送"));
    }

    #[test]
    fn mismatched_or_missing_backend_bound_ca_url_is_rejected_not_fabricated() {
        let mut state = state();
        state.snapshot = SnapshotState::Ready(Box::new(snapshot("192.0.2.1", 8088, 0)));
        state.d5_setup.apply_setup(&SetupInfo {
            platform: "macos".into(),
            data_dir: "/tmp/unused".into(),
            passthrough_path: "/tmp/unused/passthrough.txt".into(),
            gateway_supported: true,
            lan_ip: "192.168.3.207".into(),
            quic_policy: "block".into(),
            proxy_port: 18088,
            transparent_port: 18089,
            web_port: 18899,
            ca_port: 18090,
            ca_url: "http://198.18.0.1:18090/ca.crt".into(),
            ca_page_url: "http://198.18.0.1:18090/".into(),
            gateway_active: false,
        });
        let guide = GuideModel::from_state(&state);
        assert!(guide.lan_available);
        assert_eq!(guide.proxy_endpoint, "192.168.3.207:18088");
        assert!(!guide.ca_page_available);
        assert!(guide.ca_page_url.is_empty());
        assert!(guide.public_ca.qr_payload.is_empty());
        assert!(guide.ca_page_line().contains("暂不可用"));
        assert!(guide.ca_page_line().contains("不匹配或未真实绑定"));
        assert!(!guide.ca_page_line().contains("198.18.0.1"));
        assert!(
            !guide
                .ca_install_step()
                .contains("http://192.168.3.207:18090/")
        );

        // Port > 0 with empty backend URLs must not fabricate a QR/page URL.
        state.d5_setup.apply_setup(&SetupInfo {
            platform: "macos".into(),
            data_dir: "/tmp/unused".into(),
            passthrough_path: "/tmp/unused/passthrough.txt".into(),
            gateway_supported: true,
            lan_ip: "192.168.3.207".into(),
            quic_policy: "block".into(),
            proxy_port: 18088,
            transparent_port: 18089,
            web_port: 18899,
            ca_port: 18090,
            ca_url: String::new(),
            ca_page_url: String::new(),
            gateway_active: false,
        });
        let guide = GuideModel::from_state(&state);
        assert!(!guide.ca_page_available);
        assert!(guide.public_ca.qr_payload.is_empty());
        assert!(guide.ca_page_line().contains("尚未报告真实绑定"));
    }

    #[test]
    fn unified_wifi_only_gateway_and_advanced_wireguard_copy_matches_adr_0021() {
        let state = state();
        let guide = GuideModel::from_state(&state);
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("SingBox 透明网关"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("路由器/网关"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("HTTP 代理设为关闭"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("IP 设置 → 静态"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("DNS=原路由器/DHCP 下发的值"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("VPN=关闭"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("手机侧无需 root/ADB 或改路由器"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("改回 DHCP/自动"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("root/TUN/pf"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("GPL-3.0 sing-box"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("不捆绑"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("Desktop 不自提权"));
        assert!(WIFI_ONLY_GATEWAY_NOTE.contains("回退 HTTP 代理"));
        assert!(WIREGUARD_ADVANCED_NOTE.contains("高级/开发者 opt-in"));
        assert!(WIREGUARD_ADVANCED_NOTE.contains("WireGuard 客户端"));
        assert!(WIREGUARD_ADVANCED_NOTE.contains("VPN"));
        assert!(WIREGUARD_ADVANCED_NOTE.contains("不属于普通 Wi‑Fi-only 网关主流程"));
        let gateway = guide.wifi_only_gateway_steps().join("\n");
        assert!(gateway.contains("只通过 Wi‑Fi 设置"));
        assert!(gateway.contains("路由器/网关"));
        assert!(gateway.contains("HTTP 代理设为“关闭”"));
        assert!(gateway.contains("IP 设置 → 静态"));
        assert!(gateway.contains("同网段且未被占用的手机 IP"));
        assert!(gateway.contains("DNS 填原路由器/DHCP 下发的值"));
        assert!(gateway.contains("VPN 也关闭"));
        assert!(gateway.contains("手机侧无需 root/ADB"));
        assert!(gateway.contains("改回 DHCP/自动"));
        assert!(gateway.contains("不需要 WireGuard 客户端"));
        assert!(gateway.contains("root/管理员权限"));
        assert!(gateway.contains("GPL-3.0 sing-box"));
        assert!(gateway.contains("Desktop 不自提权"));
        assert!(gateway.contains("回退") || gateway.contains("改用第 1 节 HTTP 代理"));
        let wireguard = guide.advanced_wireguard_steps().join("\n");
        assert!(wireguard.contains("高级/开发者"));
        assert!(wireguard.contains("WireGuard 客户端"));
        assert!(wireguard.contains("VPN"));
        assert!(wireguard.contains("不能只靠 Wi‑Fi 设置接入"));
        assert!(!wireguard.contains("设备开启 WireGuard VPN 后访问"));
    }

    #[test]
    fn ordinary_and_wifi_gateway_steps_match_lite_four_step_order() {
        let mut state = state();
        state.snapshot = SnapshotState::Ready(Box::new(snapshot("192.168.3.207", 8088, 18090)));
        state.d5_setup.apply_setup(&SetupInfo {
            platform: "macos".into(),
            data_dir: "/tmp/unused".into(),
            passthrough_path: "/tmp/unused/passthrough.txt".into(),
            gateway_supported: true,
            lan_ip: "192.168.3.207".into(),
            quic_policy: "block".into(),
            proxy_port: 18088,
            transparent_port: 18089,
            web_port: 18899,
            ca_port: 18090,
            ca_url: "http://192.168.3.207:18090/ca.crt".into(),
            ca_page_url: "http://192.168.3.207:18090/".into(),
            gateway_active: false,
        });
        let guide = GuideModel::from_state(&state);
        let ordinary = [
            guide.ca_install_step(),
            guide.proxy_step(),
            guide.verify_step(),
            guide.cleanup_step(),
        ];
        for (step, expected) in
            ordinary
                .iter()
                .zip(["① 公开 CA", "② 设置手机 Wi‑Fi", "③ 验证", "④ 清理并恢复"])
        {
            assert!(step.starts_with(expected), "unexpected step: {step}");
        }
        assert!(ordinary[0].contains("扫码先打开公开 CA 页面"));
        assert!(ordinary[0].contains("下载公开 CA 证书（ca.crt）"));
        assert!(ordinary[0].contains("手动安装并信任"));
        assert!(ordinary[1].contains("手机只通过 Wi‑Fi 设置接入"));
        assert!(ordinary[1].contains("不需要安装 WireGuard 客户端，也不需要手机 VPN"));
        assert!(ordinary[3].contains("移除 “ProxyBot Local CA”"));
        assert!(ordinary[3].contains("重启手机清除缓存代理"));
        let gateway = guide.wifi_only_gateway_steps();
        assert_eq!(gateway.len(), 4);
        for (step, expected) in
            gateway
                .iter()
                .zip(["① 公开 CA", "② 设置手机 Wi‑Fi", "③ 验证", "④ 清理并恢复"])
        {
            assert!(
                step.starts_with(expected),
                "unexpected gateway step: {step}"
            );
        }
        assert!(gateway[1].contains("手机只通过 Wi‑Fi 设置接入"));
        assert!(gateway[1].contains("不需要 WireGuard 客户端"));
        assert!(gateway[1].contains("改用第 1 节 HTTP 代理"));
        assert!(gateway[3].contains("改回 DHCP/自动"));
        assert!(gateway[3].contains("移除 “ProxyBot Local CA”"));
    }

    #[test]
    fn beginner_quick_start_is_short_dynamic_and_keeps_gateway_conditional() {
        let mut state = state();
        state.snapshot = SnapshotState::Ready(Box::new(snapshot("192.168.3.207", 8088, 0)));
        state.d5_setup.apply_setup(&SetupInfo {
            platform: "macos".into(),
            data_dir: "/tmp/unused".into(),
            passthrough_path: "/tmp/unused/passthrough.txt".into(),
            gateway_supported: true,
            lan_ip: "192.168.3.207".into(),
            quic_policy: "direct".into(),
            proxy_port: 18088,
            transparent_port: 18089,
            web_port: 18899,
            ca_port: 18090,
            ca_url: "http://192.168.3.207:18090/ca.crt".into(),
            ca_page_url: "http://192.168.3.207:18090/".into(),
            gateway_active: false,
        });
        let guide = GuideModel::from_state(&state);

        let http = guide.quick_http_steps();
        assert_eq!(http.len(), 5);
        for (step, prefix) in http.iter().zip([
            "① 启动主机",
            "② 安装 CA",
            "③ 设置 HTTP 代理",
            "④ 验证",
            "⑤ 停止",
        ]) {
            assert!(step.starts_with(prefix), "unexpected beginner step: {step}");
        }
        assert!(http.join("\n").contains("192.168.3.207"));
        assert!(http.join("\n").contains("18088"));
        assert!(http.join("\n").contains("ca.crt"));

        let gateway = guide.quick_gateway_steps();
        assert_eq!(gateway.len(), 4);
        assert!(gateway[0].contains("HTTP 代理没有任何记录"));
        assert!(gateway[1].contains("Desktop 尚未内置该组件"));
        assert!(gateway[1].contains("192.168.3.207"));
        assert!(gateway[3].contains("IPv4 TCP 80/443"));

        let beginner = http.join("\n") + "\n" + &gateway.join("\n");
        for internal in ["lease", "flow counter", "compatibility doctor", "peer"] {
            assert!(
                !beginner.contains(internal),
                "internal term leaked: {internal}"
            );
        }
    }

    #[test]
    fn android_ca_note_covers_user_ca_limits_diagnostic_and_cleanup() {
        let state = state();
        let note = GuideModel::from_state(&state).android_ca_note();
        for expected in [
            "更多安全设置",
            "MIUI 旧代理缓存",
            "重启手机",
            "用户 CA",
            "无需 root",
            "不会自动安装为系统根 CA",
            "信任的凭据 → 用户",
            "ProxyBot Local CA",
            "小米/MIUI 自带浏览器",
            "并非来自可信的授权中心",
            "TLS 尝试",
            "curl --cacert",
            "仅用于排查",
            "不代表浏览器/系统信任库已信任",
            "退出 60",
            "不要关闭或忽略安全警告",
            "root 手机",
            "移除 “ProxyBot Local CA”",
            "关闭/自动",
            "停止/退出 Mac 上的 ProxyBot",
        ] {
            assert!(
                note.contains(expected),
                "android CA note missing: {expected}"
            );
        }
    }
}
