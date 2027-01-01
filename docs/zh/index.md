![ProxyBot logo](../assets/brand/ProxyBot.svg)

# ProxyBot

**通过一台主机检查手机和电脑的 HTTP/HTTPS 流量。**

ProxyBot 安装在一台主机电脑上，提供两个独立版本。被测试设备不需要安装 ProxyBot，
只需要下载公开 CA 并使用操作系统自带的网络设置。

## 任选一个版本

| 版本 | 当前发布 | 适用方式 |
| --- | --- | --- |
| **Lite** | [`minimal-v2.3.1`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1) | 小型 CLI + 浏览器 UI；macOS arm64/x64、Windows x64 |
| **Desktop** | [`desktop-v0.0.2-preview.3`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3) | 原生 macOS arm64 未签名 Preview；内置引擎与 Gateway sidecar |

在 macOS 上，任选一个版本都能完成普通完整流程。Desktop 不需要另外安装 Lite，Lite 也
不依赖 Desktop。

[用户手册](manual.md){ .md-button .md-button--primary }
[快速开始](getting-started.md){ .md-button }
[当前版本](../release-2.3.1-preview3.md){ .md-button }

## 四步使用

1. **在客户端同一 Wi-Fi/局域网内启动一个主机版本。**
2. **从 `http://<主机 IP>:8090/` 下载并信任公开 CA。**
3. **选择一种客户端模式：**

   | 模式 | 客户端网络设置 |
   | --- | --- |
   | **HTTP 代理** | 代理 `<主机 IP>:8088`；DHCP、网关和 DNS 保持自动 |
   | **Wi-Fi-only Gateway** | 同网段未占用静态 IP、路由器/网关 `<主机 IP>`、路由器 DNS、代理/VPN 关闭；测后恢复 DHCP |

4. **打开 `https://example.com` 验证**，结束后恢复客户端并停止主机服务。

[用户手册](manual.md)分别列出 Android、iOS、Windows、macOS、Linux 在两种模式下的步骤。
Linux 在这里是客户端；2.3.1 已发布的主机包支持 macOS，Lite 另有 Windows x64。

## 功能和边界

- 客户端信任 CA 且不固定证书时，可查看 HTTP/HTTPS/WebSocket 头、体、历史、规则与导出。
- 普通 Wi-Fi-only Gateway 经 macOS SingBox/TUN/pf 转发，需要管理员/TUN/pf 和操作者自行
  安装的外部 GPL-3.0 `sing-box`；ProxyBot 不捆绑该程序。
- UDP、QUIC、DNS 不解密；固定证书或不信任用户 CA 的应用可能显示 TLS 警告，ProxyBot
  不会绕过。
- 发布包是未签名开源社区构建；当前 Desktop 是未签名 Preview，不是签名稳定版。

完整证据与边界见 [Gateway Beta](../gateway-beta.md)、[状态](../status.md)、
[发布检查清单](../release-checklist.md)和[许可说明](../legal/sing-box.md)。

请仅在拥有或获准测试的设备与网络上使用 ProxyBot。抓包流量、私钥和证书均属敏感信息。
