//! Public CA QR model shared by Desktop Setup and the in-app guide.
//!
//! The QR code encodes the public CA **page** URL (`ca_page_url`) reported by
//! the backend only after MIN-65 has actually bound the CA HTTP listener. The
//! phone scans the QR to open that page, then taps the page's download link
//! for `ca.crt` and installs the public CA manually. The model never encodes
//! a direct `/ca.crt` link, never fabricates a URL from a port alone, and never
//! contains or asks for `ca.key`/private key material.

use crate::lan::usable_lan_ip;
use qrcode::{Color as QrColor, QrCode};

pub const PUBLIC_CA_QR_TITLE: &str = "公开 CA 二维码";
pub const PUBLIC_CA_QR_FLOW: &str =
    "扫码先打开公开 CA 页面 → 下载公开 CA 证书（ca.crt）→ 手动安装并信任";
pub const PHONE_WIFI_ONLY_NOTE: &str =
    "手机主路径只通过 Wi‑Fi 设置接入；普通流程与网关主路径都不要求安装 WireGuard 客户端或 VPN。";
pub const QR_MODULE_SCALE: u32 = 3;
pub const QR_QUIET_ZONE_MODULES: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicCaQrModel {
    pub available: bool,
    pub lan_ip: String,
    pub ca_port: u16,
    /// Backend-reported public certificate download URL (validated same-source).
    pub ca_url: String,
    /// Backend-reported public CA page URL; this exact real-bound URL is the QR payload.
    pub ca_page_url: String,
    pub qr_payload: String,
    pub unavailable_reason: String,
}

impl PublicCaQrModel {
    /// Build only from backend-reported fields (SetupInfo after MIN-65 bind).
    /// A non-zero port or a reachable LAN without a matching backend-reported
    /// `ca_page_url` is an honest unavailable state; no URL is fabricated.
    pub fn from_setup_fields(
        lan_raw: &str,
        ca_port: u16,
        ca_url_raw: &str,
        ca_page_url_raw: &str,
    ) -> Self {
        let Some(lan_ip) = usable_lan_ip(lan_raw) else {
            return Self::unavailable(
                ca_port,
                "未检测到可用局域网地址；请连接 Wi-Fi/以太网或设置 PROXYBOT_LAN_IP 后重启应用",
            );
        };
        if ca_port == 0 {
            return Self::unavailable(
                0,
                "公开 CA 页面未监听/未由后端真实绑定（ca_port=0）；等待 Setup 报告可用 CA 端口后再扫码",
            );
        }
        let page = ca_page_url_raw.trim();
        if page.is_empty() {
            return Self::unavailable(
                ca_port,
                "后端尚未报告真实绑定的公开 CA 页面 URL（等待 MIN-65 CA 服务绑定成功）",
            );
        }
        let prefix = format!("http://{lan_ip}:{ca_port}");
        let expected_page = format!("{prefix}/");
        if page != expected_page {
            return Self::unavailable(
                ca_port,
                "后端报告的公开 CA 页面 URL 与当前可达 LAN/端口不匹配或未真实绑定",
            );
        }
        let ca = ca_url_raw.trim();
        let ca_url = if ca == format!("{prefix}/ca.crt") {
            ca.to_string()
        } else {
            String::new()
        };
        Self {
            available: true,
            lan_ip,
            ca_port,
            ca_url,
            ca_page_url: page.to_string(),
            qr_payload: page.to_string(),
            unavailable_reason: String::new(),
        }
    }

    pub fn unavailable(ca_port: u16, reason: &str) -> Self {
        Self {
            available: false,
            lan_ip: String::new(),
            ca_port,
            ca_url: String::new(),
            ca_page_url: String::new(),
            qr_payload: String::new(),
            unavailable_reason: reason.to_string(),
        }
    }

    pub fn title(&self) -> &'static str {
        PUBLIC_CA_QR_TITLE
    }

    pub fn instructions(&self) -> String {
        if self.available {
            format!(
                "{}：{}。iOS：设置 → 通用 → 关于本机 → 证书信任设置完全信任；Android：设置 → 安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书（Xiaomi/MIUI Android 13 实测；其他厂商可能不同），作为用户 CA。仅编码后端真实绑定的公开 CA 页面地址；不含/不分享 ca.key/私钥。",
                PUBLIC_CA_QR_TITLE, PUBLIC_CA_QR_FLOW
            )
        } else {
            format!(
                "{}暂不可用：{}。请先修复局域网/CA 下载页并等待后端真实绑定；临时仍可在 Setup 的 CA 卡片手动“显示 CA 证书/复制 CA 证书”，只传公开 CA 证书（ca.crt），绝不要传 ca.key/私钥。",
                PUBLIC_CA_QR_TITLE, self.unavailable_reason
            )
        }
    }

    pub fn qr_bitmap(&self) -> Option<QrBitmap> {
        if !self.available || self.qr_payload.trim().is_empty() {
            return None;
        }
        render_qr_bitmap(&self.qr_payload)
    }

    pub fn qr_render(&self) -> Option<(rune::Pixels, u32)> {
        let bitmap = self.qr_bitmap()?;
        let side = bitmap.width;
        Some((
            rune::Pixels::from_rgba(bitmap.width, bitmap.height, bitmap.rgba),
            side,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrBitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Render a crisp black-on-white RGBA QR bitmap with a 4-module quiet zone.
pub fn render_qr_bitmap(payload: &str) -> Option<QrBitmap> {
    if payload.trim().is_empty() {
        return None;
    }
    let code = QrCode::new(payload.as_bytes()).ok()?;
    let modules = code.width() as u32;
    let colors = code.to_colors();
    let side = (modules + QR_QUIET_ZONE_MODULES * 2) * QR_MODULE_SCALE;
    if side == 0 || side > 1024 {
        return None;
    }
    let pixels = (side * side) as usize;
    let mut rgba = vec![255u8; pixels * 4];
    for y in 0..modules {
        for x in 0..modules {
            if colors[(y * modules + x) as usize] != QrColor::Dark {
                continue;
            }
            let origin_x = (x + QR_QUIET_ZONE_MODULES) * QR_MODULE_SCALE;
            let origin_y = (y + QR_QUIET_ZONE_MODULES) * QR_MODULE_SCALE;
            for dy in 0..QR_MODULE_SCALE {
                for dx in 0..QR_MODULE_SCALE {
                    let px = origin_x + dx;
                    let py = origin_y + dy;
                    let index = ((py * side + px) * 4) as usize;
                    rgba[index..index + 3].copy_from_slice(&[0, 0, 0]);
                }
            }
        }
    }
    Some(QrBitmap {
        width: side,
        height: side,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_ca_qr_payload_is_backend_bound_page_url_not_direct_ca_crt() {
        let model = PublicCaQrModel::from_setup_fields(
            "192.168.3.207",
            18090,
            "http://192.168.3.207:18090/ca.crt",
            "http://192.168.3.207:18090/",
        );
        assert!(model.available);
        assert_eq!(model.lan_ip, "192.168.3.207");
        assert_eq!(model.ca_page_url, "http://192.168.3.207:18090/");
        assert_eq!(model.ca_url, "http://192.168.3.207:18090/ca.crt");
        assert_eq!(model.qr_payload, model.ca_page_url);
        assert!(!model.qr_payload.contains("/ca.crt"));
        assert!(model.qr_bitmap().is_some());
        let text = model.instructions();
        assert!(text.contains("公开 CA 二维码"));
        assert!(text.contains("扫码先打开公开 CA 页面"));
        assert!(text.contains("下载公开 CA 证书（ca.crt）"));
        assert!(text.contains("手动安装"));
        assert!(text.contains("用户 CA"));
        assert!(text.contains("更多安全设置"));
        assert!(text.contains("其他厂商可能不同"));
        assert!(text.contains("用户 CA"));
        assert!(text.contains("公开 CA 页面地址"));
        assert!(text.contains("ca.key"));
        assert!(!text.contains("198.18.0.1"));
    }

    #[test]
    fn missing_or_unbound_backend_url_never_fabricates_qr() {
        for (lan, port, ca_url, page_url, expected) in [
            ("192.168.3.207", 0, "", "", "ca_port=0"),
            (
                "192.168.3.207",
                18090,
                "",
                "",
                "尚未报告真实绑定的公开 CA 页面 URL",
            ),
            (
                "192.168.3.207",
                18090,
                "http://192.168.3.207:18090/ca.crt",
                "http://198.18.0.1:18090/",
                "不匹配或未真实绑定",
            ),
            (
                "192.168.3.207",
                18090,
                "http://192.168.3.207:18090/ca.crt",
                "http://192.168.3.207:18091/",
                "不匹配或未真实绑定",
            ),
            (
                "",
                18090,
                "http://192.168.3.207:18090/ca.crt",
                "http://192.168.3.207:18090/",
                "未检测到可用局域网地址",
            ),
            (
                "198.18.0.1",
                18090,
                "http://198.18.0.1:18090/ca.crt",
                "http://198.18.0.1:18090/",
                "未检测到可用局域网地址",
            ),
        ] {
            let model = PublicCaQrModel::from_setup_fields(lan, port, ca_url, page_url);
            assert!(
                !model.available,
                "{lan}:{port}/{page_url} must be unavailable"
            );
            assert!(model.qr_payload.is_empty());
            assert!(model.qr_bitmap().is_none());
            assert!(model.ca_page_url.is_empty());
            assert!(
                model.instructions().contains(expected),
                "{}",
                model.instructions()
            );
            assert!(!model.instructions().contains("http://"));
        }
    }

    #[test]
    fn qr_bitmap_has_quiet_zone_finder_pattern_and_deterministic_pixels() {
        let model = PublicCaQrModel::from_setup_fields(
            "192.168.3.207",
            18090,
            "http://192.168.3.207:18090/ca.crt",
            "http://192.168.3.207:18090/",
        );
        let first = model.qr_bitmap().expect("qr bitmap");
        let second = render_qr_bitmap(&model.qr_payload).expect("qr bitmap");
        assert_eq!(first, second);
        assert_eq!(first.width, first.height);
        assert_eq!(first.rgba.len(), (first.width * first.height * 4) as usize);
        let pixel = |x: u32, y: u32| -> [u8; 3] {
            let i = ((y * first.width + x) * 4) as usize;
            [first.rgba[i], first.rgba[i + 1], first.rgba[i + 2]]
        };
        assert_eq!(pixel(0, 0), [255, 255, 255]);
        let start = QR_QUIET_ZONE_MODULES * QR_MODULE_SCALE;
        assert_eq!(pixel(start, start), [0, 0, 0]);
        assert_eq!(pixel(start + QR_MODULE_SCALE, start), [0, 0, 0]);
        let dark = first
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] == 0)
            .count();
        let total = (first.width * first.height) as usize;
        assert!(dark > total / 10 && dark < total * 7 / 10);
    }

    #[test]
    fn unified_flow_copy_requires_wifi_only_and_no_wireguard_vpn_for_normal_users() {
        assert!(PHONE_WIFI_ONLY_NOTE.contains("只通过 Wi‑Fi 设置接入"));
        assert!(PHONE_WIFI_ONLY_NOTE.contains("不要求安装 WireGuard 客户端或 VPN"));
        assert!(PUBLIC_CA_QR_FLOW.contains("扫码先打开公开 CA 页面"));
        assert!(PUBLIC_CA_QR_FLOW.contains("下载公开 CA 证书（ca.crt）"));
        assert!(PUBLIC_CA_QR_FLOW.contains("手动安装"));
    }
}
