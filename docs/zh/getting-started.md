# 快速开始

ProxyBot 安装在一台**主机电脑**上。被测试设备不需要安装 ProxyBot 应用，只需要用浏览器
下载公开 CA，并在系统自带的网络设置里完成代理或 Gateway 配置。Android、iOS、
Windows、macOS、Linux 的两种模式步骤见[用户手册](manual.md)。

## 1. 任选 Lite 或 Desktop

两个版本彼此独立，任选一个即可完成普通用户的完整流程。

| 版本 | 当前已发布下载 | 说明 |
| --- | --- | --- |
| **Lite** | [`minimal-v2.3.0`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.0) | 小型 CLI + 浏览器 UI；macOS arm64/x64、Windows x64 |
| **Desktop** | [`desktop-v0.0.2-preview.2`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.2) | 原生 macOS arm64 未签名 Preview；内置引擎和 Gateway sidecar |

使用 Desktop 不需要另外安装 Lite；使用 Lite 也不需要 Desktop。当前 Desktop 是未签名
开源社区 Preview，不是签名稳定版。当前没有 Linux 宿主包。

## 2. 启动主机

让主机与客户端设备处于同一 Wi-Fi/局域网：

- Lite HTTP 代理：运行 `proxybot start`。
- Desktop HTTP 代理：打开 **Traffic**，必要时启动本地代理。
- Gateway：在 Desktop 的 **Gateway** 页面或 Lite 的 `gateway start` 启动普通
  WiFi-only Gateway。当前要求 macOS 主机、管理员权限/TUN/pf，以及操作者自行安装的
  外部 GPL-3.0 `sing-box`（启用 `with_gvisor`）；ProxyBot 不捆绑该程序。

从应用画面确认 **主机 IP** 和 HTTP 代理端口（通常 `8088`）。

## 3. 配置客户端

两种模式共用同一步 CA 准备：

1. 浏览器打开 `http://<主机 IP>:8090/`，下载 `proxybot-ca.crt`。
2. 在客户端的系统凭据设置中信任它。Android/iOS 使用系统 CA/描述文件流程；
   Windows/macOS/Linux 使用系统证书管理器或浏览器信任库。

然后二选一：

| 模式 | 客户端只改什么 | 核心设置 |
| --- | --- | --- |
| **HTTP 代理** | 只改代理 | 主机 `<主机 IP>`、端口 `8088`；IP 与 DNS 保持自动 |
| **Wi-Fi-only Gateway** | 改 IPv4 网关 | 同网段未占用静态 IP、路由器/网关 `<主机 IP>`、DNS `<路由器 DNS>`、代理/VPN 关闭；测后恢复 DHCP |

各操作系统的具体入口见[用户手册](manual.md)。Linux 没有覆盖所有发行版的统一
Wi-Fi/CA 界面，手册给出 GNOME/KDE 入口和证书说明。

## 4. 验证与恢复

客户端打开 `https://example.com`。CA 已信任且应用不固定证书时，请求应出现在 Lite Web UI
或 Desktop Traffic。UDP、QUIC、DNS 不解密。

测试结束后关闭代理或恢复 DHCP/自动，停止主机代理或 Gateway；如果不再测试，移除
ProxyBot CA 并删除下载的证书。

## 当前版本与边界

当前 Lite 为 **2.3.0** 未签名开源社区版；Desktop 为未签名 **0.0.2 Preview 2**，内置
Lite 2.3.0 Gateway sidecar。准确发布证据和平台边界见[当前版本](release-2.3.0-preview2.md)、
[状态](status.md)与[发布检查清单](release-checklist.md)。托管 CI 不等同于实机验收。
