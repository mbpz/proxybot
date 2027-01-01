//! Legacy guide constants kept only for advanced diagnostics copy.
//!
//! The user-facing onboarding flow now lives in `wizard.rs` (MIN-98) and the
//! mode selection/status/copy contract lives in `product.rs` (MIN-94/95). The
//! old long-form guide that told users to install sing-box, run root/TUN/pf or
//! set `PROXYBOT_LAN_IP` has been removed from the user path.

/// Technical note shown inside advanced diagnostics for the gateway card.
/// It must not be used as user onboarding copy.
pub const WIFI_ONLY_GATEWAY_NOTE: &str = "技术说明：局域网透明网关使用应用内置并校验的网关运行组件；首次使用可能需要在系统弹窗中授权后台服务。普通用户不需要安装外部程序、打开终端或填写路径。";

/// Technical note shown inside advanced diagnostics for the WireGuard card.
pub const WIREGUARD_ADVANCED_NOTE: &str = "技术说明：WireGuard 路径需要设备端安装 WireGuard 客户端并导入连接配置；设备可跨网络接入。正常使用不需要终端命令。";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_guide_copy_no_longer_requires_external_programs_or_terminal() {
        for note in [WIFI_ONLY_GATEWAY_NOTE, WIREGUARD_ADVANCED_NOTE] {
            for forbidden in [
                "PROXYBOT_SINGBOX",
                "PROXYBOT_LAN_IP",
                "自行安装",
                "sudo",
                "TUN/pf",
                "LaunchDaemon",
            ] {
                assert!(!note.contains(forbidden), "legacy copy leaks {forbidden}");
            }
        }
    }
}
