//! In-app getting-started guide model.
//!
//! The guide reads only real, already-redacted shell state: setup ports/LAN hint,
//! CA page URL, connection and gateway summaries. It never invents an address or
//! claims a listener exists when the backend reported none.

use crate::app::{AppState, SnapshotState};
use crate::lan::{canonical_ca_urls, usable_lan_ip};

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
        let (ca_url, ca_page_url) = canonical_ca_urls(&lan_ip, ca_port);
        let proxy_endpoint = if lan_available {
            format!("{lan_ip}:{proxy_port}")
        } else if snapshot_ready {
            format!("未检测到可用局域网地址（端口 {proxy_port}）")
        } else {
            format!("本机端口 {proxy_port}（局域网 IP 读取中）")
        };
        let ca_page_available = !ca_page_url.trim().is_empty();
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
                "HTTP 代理：{}（局域网 IP {} · 端口 {}）",
                self.proxy_endpoint, self.lan_ip, self.proxy_port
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

    /// Live CA page state. If Setup reports a CA page URL it is derived from
    /// the same validated LAN IP + ca_port. If the backend reported no CA page
    /// listener or no LAN candidate, say so honestly instead of fabricating a
    /// URL or showing a TUN address as the phone address.
    pub fn ca_page_line(&self) -> String {
        if self.ca_page_available {
            format!("CA 页面：{}", self.ca_page_url)
        } else if !self.snapshot_ready {
            format!("CA 页面：正在读取后台设置（ca_port={}）", self.ca_port)
        } else if !self.lan_available {
            if self.ca_port > 0 {
                format!(
                    "CA 页面：未检测到可用局域网地址（ca_port={}），无法生成手机可访问的 CA 页面 URL；请连接 Wi-Fi/以太网或设置 PROXYBOT_LAN_IP 后重启；仍可在 Setup 的 CA 卡片点“显示 CA 证书”/“复制 CA 证书”，再用隔空投送或系统文件传到手机；只传 ca.crt，绝不要传 ca.key",
                    self.ca_port
                )
            } else {
                "CA 页面：未监听/未提供（ca_port=0）；当前也未检测到可用局域网地址；请在 Setup 的 CA 卡片点“显示 CA 证书”/“复制 CA 证书”，再用隔空投送或系统文件传到手机；只传 ca.crt，绝不要传 ca.key".into()
            }
        } else {
            format!(
                "CA 页面：未监听/未提供（ca_port={}）；请在 Setup 的 CA 卡片点“显示 CA 证书”/“复制 CA 证书”，再用隔空投送或系统文件传到手机；只传 ca.crt，绝不要传 ca.key",
                self.ca_port
            )
        }
    }

    pub fn gateway_line(&self) -> String {
        format!("Gateway：{}", self.gateway_summary)
    }

    pub fn ca_install_step(&self) -> String {
        if self.ca_page_available {
            format!(
                "③ 安装并信任 CA：在设备浏览器打开 {} 下载 CA 证书，安装后在系统设置中完全信任（iOS：设置 → 通用 → 关于本机 → 证书信任设置；Android：安装用户 CA）。可在 Setup 的 CA 卡片核对证书；绝不分享 ca.key/私钥。",
                self.ca_page_url
            )
        } else if !self.lan_available && self.snapshot_ready {
            if self.ca_port > 0 {
                format!(
                    "③ 安装并信任 CA：当前未检测到可用局域网地址，无法生成可访问的 CA 页面 URL（ca_port={}）；请先连接 Wi-Fi/以太网或设置 PROXYBOT_LAN_IP 后重启。也可在 Setup · 设置与诊断 → CA 卡片点“显示 CA 证书”或“复制 CA 证书”，用隔空投送或系统文件传到手机；只传 CA 证书（ca.crt），绝不要传 ca.key/私钥。在手机上安装并完全信任该 CA（iOS：设置 → 通用 → 关于本机 → 证书信任设置；Android：安装用户 CA）。",
                    self.ca_port
                )
            } else {
                "③ 安装并信任 CA：当前 CA 页面未监听（ca_port=0），且未检测到可用局域网地址；请在 Setup · 设置与诊断 → CA 卡片点“显示 CA 证书”或“复制 CA 证书”，用隔空投送或系统文件传到手机；只传 CA 证书（ca.crt），绝不要传 ca.key/私钥。在手机上安装并完全信任该 CA（iOS：设置 → 通用 → 关于本机 → 证书信任设置；Android：安装用户 CA）。".into()
            }
        } else {
            format!(
                "③ 安装并信任 CA：当前 CA 页面未监听（ca_port={}）；请到 Setup · 设置与诊断 → CA 卡片点“显示 CA 证书”或“复制 CA 证书”，然后用隔空投送或系统文件传到手机；只传 CA 证书（ca.crt），绝不要传 ca.key/私钥。在手机上安装并完全信任该 CA（iOS：设置 → 通用 → 关于本机 → 证书信任设置；Android：安装用户 CA）。可在 Setup 核对证书。",
                self.ca_port
            )
        }
    }

    /// Android HTTPS / user-CA guidance. Kept separate from the compact
    /// first-open prompt so core steps stay visible.
    pub fn android_ca_note(&self) -> String {
        "Android HTTPS / 用户 CA 说明：ProxyBot CA 以“用户 CA”安装（无需 root；当前 Preview 不会自动安装为系统根 CA）。在 设置 → 安全/加密与凭据 → 信任的凭据 → 用户 中确认可见“ProxyBot Local CA”。用户 CA 只对愿意信任它的客户端生效：支持用户 CA 的应用（如 Chrome）可正常完成 HTTPS 抓包；小米/MIUI 自带浏览器、部分 OEM 浏览器、系统工具或无参数 curl、以及证书固定（pinning）App 仍可能提示“并非来自可信的授权中心”、告警、失败，或只在 Traffic 留下 TLS 尝试；这不等同于 CA 未安装。`curl --cacert <ca.crt>` 仅用于排查单个请求的 TLS 验证（例如 http=200、ssl_verify=0），不代表浏览器/系统信任库已信任；系统 curl 无参数退出 60 是常见现象。不要关闭或忽略安全警告，也不要 root 手机；应用仍告警时请改用支持用户 CA 的客户端或 passthrough。清理：在 信任的凭据 → 用户 中移除 “ProxyBot Local CA”，并在设备 Wi-Fi 将 HTTP 代理恢复为“关闭/自动”，再停止/退出 Mac 上的 ProxyBot。".into()
    }

    pub fn proxy_step(&self) -> String {
        if !self.lan_available {
            if !self.snapshot_ready {
                format!(
                    "② 手机 HTTP 代理：等待后台快照读取局域网 IP/端口（当前端口 {}）；加载后此处会显示真实地址。",
                    self.proxy_port
                )
            } else {
                format!(
                    "② 手机 HTTP 代理：未检测到可用局域网地址（不会使用 TUN/VPN 或回环地址）；请确认 Wi-Fi/以太网已连接并拥有私网 IPv4，或设置 PROXYBOT_LAN_IP=<本机局域网 IP> 后重启（端口 {}）。",
                    self.proxy_port
                )
            }
        } else {
            format!(
                "② 手机 HTTP 代理：在设备 Wi-Fi 设置 → 配置代理 → 手动，服务器填 {}，端口填 {}（完整地址：{}）。",
                self.lan_ip, self.proxy_port, self.proxy_endpoint
            )
        }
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
        assert!(step.contains("只传 CA 证书（ca.crt）"));
        assert!(step.contains("绝不要传 ca.key"));
    }

    #[test]
    fn snapshot_drives_real_lan_proxy_and_ca_page_values() {
        let mut state = state();
        state.snapshot = SnapshotState::Ready(Box::new(snapshot("192.0.2.10", 18088, 18090)));
        let guide = GuideModel::from_state(&state);
        assert!(guide.snapshot_ready);
        assert_eq!(guide.lan_ip, "192.0.2.10");
        assert_eq!(guide.proxy_port, 18088);
        assert_eq!(guide.proxy_endpoint, "192.0.2.10:18088");
        assert!(guide.ca_page_available);
        assert_eq!(guide.ca_page_url, "http://192.0.2.10:18090/");
        assert!(guide.proxy_step().contains("192.0.2.10"));
        assert!(guide.proxy_step().contains("18088"));
        assert!(guide.ca_install_step().contains("http://192.0.2.10:18090/"));
        assert!(guide.ca_page_line().contains("http://192.0.2.10:18090/"));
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
        assert!(step.contains("只传 CA 证书（ca.crt）"));
        assert!(step.contains("绝不要传 ca.key"));
        let status = guide.ca_page_line();
        assert!(status.contains("未监听"));
        assert!(status.contains("隔空投送"));
        assert!(status.contains("系统文件"));
        assert!(status.contains("只传 ca.crt"));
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
        assert_eq!(guide.web_url, "http://192.168.3.207:18899");
        assert!(
            guide
                .ca_install_step()
                .contains("http://192.168.3.207:18090/")
        );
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
    fn ca_urls_are_derived_from_validated_lan_even_if_raw_setup_url_lags() {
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
        assert_eq!(guide.ca_url, "http://192.168.3.207:18090/ca.crt");
        assert_eq!(guide.ca_page_url, "http://192.168.3.207:18090/");
        assert!(!guide.ca_page_line().contains("198.18.0.1"));
        assert!(
            guide
                .ca_install_step()
                .contains("http://192.168.3.207:18090/")
        );
    }

    #[test]
    fn android_ca_note_covers_user_ca_limits_diagnostic_and_cleanup() {
        let state = state();
        let note = GuideModel::from_state(&state).android_ca_note();
        for expected in [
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
