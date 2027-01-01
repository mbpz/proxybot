# ProxyBot

[English](README.md) | **简体中文**

[![Minimal CLI CI](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml/badge.svg)](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest CLI release](https://img.shields.io/github/v/release/mbpz/proxybot?filter=minimal-v*&label=cli)](https://github.com/mbpz/proxybot/releases)

ProxyBot 是一款面向移动端和测试设备的开源社区版轻量级 MITM 流量调试工具。
Rust CLI 提供显式 HTTP 代理、本地 Web UI、本地生成的 CA、SQLite 历史、规则、
抓包导出，以及可选的 macOS Gateway Beta。Gateway 同时提供 Rust 原生 WireGuard
Release Candidate（opt-in）和默认/回退的 SingBox Beta 兼容后端；后者使用单独安装
的 GPL-3.0 sing-box，ProxyBot 不捆绑该程序。

独立的 Rune 原生桌面客户端与 CLI 共享 `proxybot-core` 和 `proxybot-engine`。
ProxyBot 是不上架 Apple App Store 的开源社区版；macOS 社区产物均为 **unsigned /
未 Developer ID 签名 / 未公证**（ADR-0020）。

**发布状态：** **ProxyBot CLI 2.3.0** 已发布到
[`minimal-v2.3.0`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.0)，
包含 M1 全设备覆盖基础、Lite/Desktop 共享 profile 与 Rust WireGuard Gateway RC
opt-in。**ProxyBot Desktop 0.0.2 Preview 2** 已作为未签名 prerelease 发布到
[`desktop-v0.0.2-preview.2`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.2)，
并内置同一提交的 Lite 2.3.0 sidecar。两个 tag 均指向发布提交 `b2e2b32`；
GitHub Actions run `53102427040` 与 `53102427158` 均成功。
两者均为不上架 App Store 的开源社区构建，不声称 Apple Developer ID 签名、公证或
Gatekeeper 通过；历史 2.2.0 及更早版本保持不变。

请仅在你拥有或获准测试的设备、应用和网络上使用 ProxyBot。抓包流量、私钥和
证书均属于敏感信息。

## 功能

- **HTTP/HTTPS 抓包** — 为 macOS 和 Windows x64 提供显式代理，无需管理员权限。
- **实时 Web UI** — 实时请求列表、按方法/状态/来源筛选、解密后的请求和响应头与
  Body、WebSocket 帧，以及 TLS/SNI 诊断。
- **抓包工具** — SQLite 历史记录、按当前窗口或精确主机导出 HAR，以及在 macOS
  上复制为 `sh`/`zsh` 可用的 cURL 命令。
- **规则** — 通过可编辑的 YAML 按域名后缀归类应用，并提供固定证书应用的直通列表。
- **Gateway Beta** — 仅支持 macOS 的透明 Gateway。普通 **Wi-Fi-only** 网关只使用
  透明 SingBox/TUN/pf 路径（Xiaomi/MIUI Android 13 实测：Wi‑Fi 详情 → IP 设置 → 静态，
  填同网段且未被占用的手机 IP、路由器/网关 = Mac 局域网 IP、DNS = 原路由器/DHCP 下发值，
  HTTP 代理关闭、VPN 关闭；测试后改回 DHCP/自动）；
  需要 root/TUN/pf 及单独安装的 GPL-3.0 sing-box（不捆绑）。WireGuard 是显式的
  高级/开发者 VPN opt-in（**不是 Wi-Fi-only**）：手机必须运行 WireGuard 客户端、导入
  配置/QR 并开启 VPN 隧道。2.3.0 的 M1 基础发布逐类 L3/L4 观测和无负载流证据；
  HTTP/HTTPS/WSS 明文仍以客户端信任用户 CA 且不固定证书为条件。
- **原生桌面 Preview** — 基于 Rune 的纯 Rust macOS arm64 客户端，通过共享
  engine 提供 Traffic、Devices、Gateway 和 Setup 页面，并带应用内中文使用指南
  与公开 CA 二维码（后端真实绑定 `ca_page_url`：扫码 → 打开页面 → 下载 `ca.crt`
  → 手动安装）。普通 HTTP 代理与普通网关主路径只使用手机 Wi‑Fi 设置接入，普通
  用户流程不要求 WireGuard 客户端或 VPN；普通网关仅支持 SingBox 透明网关
  （macOS root/TUN/pf + 外部 GPL-3.0 sing-box，Desktop 不自提权）；WireGuard 仅
  为明确的高级/开发者 opt-in。Preview 2 使用共享产品 profile/CA/历史/规则，
  Desktop 与 Lite 切换无需重新安装 CA。社区构建未签名；Windows x64 仅完成编译验证。

## 安装

**macOS** — 下载匹配的发布包，校验 SHA-256，并安装到 `~/.local/bin`：

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version
```

最新**已发布**的 **2.3.0** 是包含 M1 覆盖基础与 Rust WireGuard Gateway RC 的未签名开源社区版。
如需固定版本，可在运行安装脚本时设置 `PROXYBOT_VERSION=2.3.0`：

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version                     # 预期：proxybot 2.3.0
```

仍可通过 `sh minimal/package.sh` 从源码构建；历史 `2.1.1` 资产不变且早于 Gateway。

这些产物是 **unsigned 社区构建**：不要求也不声称 Developer ID 签名、公证、
staple 或 Gatekeeper 验证。arm64 上 Rust 链接器可能附带 ad-hoc 链接签名
（不是 Apple 签名）；Gatekeeper 可能按下载路径/策略警告或阻止，请勿关闭
Gatekeeper。详见 [Gateway 社区发布说明](docs/gateway-release-notes.md)。

**Windows x64** — 从[最新 Release](https://github.com/mbpz/proxybot/releases)下载
ZIP 和 `.sha256`，校验后解压，并运行 `proxybot.exe start`。完整 PowerShell
命令见 [Windows 安装说明](minimal/README.md#windows-x64)。

**Desktop Preview（macOS arm64）** — 未签名的
[`desktop-v0.0.2-preview.2`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.2)
社区 Preview 已作为 GitHub prerelease 发布。它不是 Developer ID 签名或公证产物；
仅有 ad-hoc 完整性签名，内置同一提交的 Lite 2.3.0 Gateway sidecar，且不是 Desktop 稳定版；
校验、安装与当前平台限制见
[Desktop 发布说明](docs/desktop-release-notes.md) 和
[desktop/README.md](desktop/README.md)。

Desktop Gateway 卡片同时显示与引擎/CLI 同源的只读 `compatibility_doctor`（普通 Wi‑Fi-only SingBox 卡片与高级 WireGuard 卡片）：typed bridge 返回 overall 与逐项 `INFO/OK/WARN/UNKNOWN/BLOCKED` 状态；失败诚实并提示回退 HTTP 代理。blocked/warning/unknown/缺失/失败不会显示为 ready/OK；doctor 仅只读探测/stat，不会启动/停止、提权或输出 secret（MIN-69）。

Desktop Setup/使用指南只在后端真实绑定公开 CA 页面 URL（`ca_page_url`，
`http://<LAN>:<ca_port>/`）后显示**公开 CA 二维码**：手机扫码先打开页面 → 点击
下载 `ca.crt` → 手动安装；不编码 `/ca.crt` 直链、不含私钥。普通 HTTP 代理与普通
网关主路径只使用手机 Wi‑Fi 设置接入，普通用户流程不要求 WireGuard 客户端或 VPN；
普通 Wi‑Fi-only 网关仅支持 SingBox 透明网关（macOS root/TUN/pf + 用户自行安装的
外部 GPL-3.0 sing-box；ProxyBot 不捆绑，Desktop 不自提权），不可用/未知时回退
显式 HTTP 代理；WireGuard 仅作为明确的高级/开发者 opt-in，需要 WireGuard 客户端/
配置/VPN。

## 快速开始

```bash
proxybot start
```

ProxyBot 会打印需要使用的地址：

```text
Web UI          http://127.0.0.1:8899
Explicit proxy  <LAN IP>:8088
CA page         http://<LAN IP>:8090/
```

1. 将手机连接到同一 Wi‑Fi。在 Web UI **Setup** 中显示**公开 CA 二维码**，手机相机
   扫码打开公开 CA 页面（`http://<LAN IP>:8090/`）→ 点击**下载 CA 证书** → 在手机上
   **手动安装并信任** `ca.crt`：
   - iOS：设置 → 通用 → VPN 与设备管理 → 安装描述文件；再进入 设置 → 通用 → 关于本机
     → 证书信任设置，对 “ProxyBot Local CA” 开启完全信任。
   - Android（Xiaomi/MIUI Android 13 实测路径）：设置 → 安全 → 更多安全设置 →
     加密与凭据 → 安装证书 → CA 证书；在 受信任的凭据 → 用户 中确认 `ProxyBot Local CA`
     （其他厂商菜单名称可能不同）。
2. 手机只修改 Wi‑Fi 设置：默认显式代理在 Wi‑Fi → 配置代理 → 手动 填
   `<LAN IP>:8088`，保持路由器/网关与 DNS 不变并保持 IP 设置为 DHCP/自动。（可选 macOS
   Beta **Wi‑Fi-only 网关**：Xiaomi/MIUI Android 13 实测进入 Wi‑Fi 详情 → IP 设置 → 静态，
   填同网段且未被占用的手机 IP、路由器/网关 = Mac 局域网 IP、DNS = 原路由器/DHCP 下发的值，
   HTTP 代理关闭、VPN 关闭；测试后改回 DHCP/自动。需要 Mac root/TUN/pf 与单独安装的
   GPL-3.0 sing-box，ProxyBot 不捆绑且不自提权；详见 [Gateway 指南](docs/gateway-beta.md)。）
3. 访问 `https://example.com`，请求会出现在 **Live** 标签页中。只传输公开 `ca.crt`；
   切勿分享 `ca.key`、私钥或 peer 配置。

显式代理不会修改宿主机的路由。ProxyBot 停止后，只影响配置了该代理的应用。

### Android HTTPS / 用户 CA 说明

ProxyBot CA 在 Android 上以**用户 CA**安装；不需要 root，当前 Preview/CLI
不会自动把它安装为系统根 CA。Xiaomi/MIUI Android 13 实测安装路径：**设置 →
安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书**；在 **受信任的凭据 →
用户** 中确认出现 `ProxyBot Local CA`（其他厂商菜单名称可能不同）。

- **用户 CA 只对愿意信任它的客户端生效。** 支持用户 CA 的应用（如 Chrome）
  可以正常完成 HTTPS 抓包；小米/MIUI 自带浏览器、部分 OEM 浏览器、系统工具
  （包括无参数的系统 curl）以及证书固定（pinning）App 仍可能提示“并非来自
  可信的授权中心”、告警、失败，或只在 Traffic 中留下 TLS 尝试；这不等于 CA
  未安装。
- **`--cacert` 仅用于排查。** `curl --cacert <ca.crt>` 只让该次命令显式信任
  这一个文件（例如排查时可见 `http=200`、`ssl_verify=0`），不代表 Android
  浏览器或系统信任库已信任它；无参数系统 curl 退出 60 是常见现象。不要把
  排查成功当作系统级信任。
- **不要削弱安全。** 不要关闭或忽略安全警告，也不要 root 手机绕过告警；应用
  仍拒绝用户 CA 时，请改用支持用户 CA 的客户端，或为证书固定应用配置
  passthrough；仅在自己拥有或获准测试的设备/网络上使用。
- **清理：** 在 **信任的凭据 → 用户** 中移除 `ProxyBot Local CA`，将设备 Wi-Fi
  的 HTTP 代理恢复为 **关闭/自动**，然后停止/退出 Mac 上的 ProxyBot（并停止
  任何 Gateway 会话）。**MIUI 旧代理缓存：** 若已在 Wi-Fi 将代理设为“无/关闭”，
  但 Xiaomi/MIUI 仍把网络验证或流量发往旧代理（仅切换 Wi-Fi 可能无效），请重启
  手机清除缓存代理，再确认正常浏览恢复。
- **Xiaomi 10 / Android 13 实测记录：** `ProxyBot Local CA` 在 信任的凭据 → 用户
  可见；`curl --cacert` 返回 `http=200`、`ssl_verify=0`；Desktop Traffic 记录到
  `protocol=https status=200`；小米自带浏览器仍告警“并非来自可信的授权中心”，
  无参数系统 curl 退出 60。见 [Android 真机验证](docs/status/2026-12-26-physical-android-phone-validation.md)。

## Web UI

- **Live** — 查看请求，按应用、主机、路径、方法、状态或来源筛选，并打开解密后的
  请求/响应详情。
- **WebSocket** — 按主机查看捕获的 WebSocket 帧。
- **TLS** — 查看被拦截的 SNI 尝试、直通状态，以及握手失败的排查提示。
- **Rules** — 编辑应用归类规则，保存后立即重新加载。
- **Setup** — 公开 CA 二维码（扫码 → 公开 CA 页面 → 下载 `ca.crt` → 手动安装/信任）、Wi‑Fi-only HTTP 代理/透明 SingBox 网关说明与只读可用性检查，以及独立的 WireGuard VPN 高级/开发者 opt-in（非 Wi-Fi-only）。

## Gateway Beta（macOS）

Gateway 仅支持 macOS。按 [ADR-0021](docs/adr/0021-wifi-only-gateway-and-ca-onboarding.md)，
普通 **Wi-Fi-only 网关**只指透明 SingBox/TUN/pf 路径：Xiaomi/MIUI Android 13 实测进入
Wi‑Fi 详情 → **IP 设置 → 静态**，填同网段且未被占用的手机 IP，**路由器/网关**设为 Mac
可达的局域网 IPv4，**DNS** 填原路由器/DHCP 下发的值，**HTTP 代理关闭**、**VPN 关闭**
（其他 Android 菜单可能不同；手机侧无需 root/ADB，也不需要改路由器）。测试后把 IP
设置改回 **DHCP/自动**，Gateway 停止后再将 Wi‑Fi 恢复自动，并确认联网恢复；显式 HTTP
代理只需手动 HTTP 代理并保持 DHCP/自动。它需要 macOS **root/TUN/pf** 及单独安装、未经修改的 **GPL-3.0
sing-box**（以 `-tags with_gvisor` 构建；ProxyBot 不捆绑、不分发、不自提权；运营者自行
负责 GPL 合规）。先运行 `proxybot gateway doctor`；blocked/warning/unknown 都不能视为
ready。手机无法设置 Wi‑Fi 网关或 Mac 条件不可用时，请使用显式 HTTP 代理。

**仅高级/开发者 — WireGuard VPN opt-in（不是 Wi‑Fi-only）：** WireGuard 是 VPN 协议，
手机必须运行 WireGuard 客户端、导入一次性 peer 配置/QR 并开启 VPN 隧道；只改手机 Wi‑Fi
网关/HTTP 代理字段无法建立连接。它不属于普通引导流程，只能显式选择
`--transport wireguard`（无需 root/TUN/pf/sing-box）。

默认 `gateway start` 仍为透明 SingBox/TUN/pf 路径（Beta），显式
`--transport singbox` 为回退/回滚；不做 GA/默认切换（ADR-0020）。两个后端共享全主机
exclusive lease，不能并行；切换保留 WireGuard peers、设备登记、旧 Gateway 状态和 SQLite
抓包历史。`proxybot gateway doctor` 输出类型化兼容性报告（root/TUN/pf、外部 sing-box
可用性/版本提示、lease 冲突、WireGuard 前置条件与迁移提示），unknown 不会报告成功。
物理 iPhone/Android/桌面 WireGuard 矩阵证据仍缺失（MIN-24 未覆盖；社区 Preview 建议标
Canceled/非阻塞，不声称真机验收）。

```bash
# 终端 1：作为本地捕获入口的 HTTP 代理
proxybot start --no-open

# 普通 Wi-Fi-only 透明网关（root + 外部 sing-box）
proxybot gateway doctor
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
proxybot gateway status
sudo proxybot gateway stop          # 恢复 pf/转发与 Wi‑Fi 自动

# 高级/开发者 WireGuard VPN opt-in（不是 Wi‑Fi-only；手机需 WireGuard 客户端/VPN）
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway status
proxybot gateway stop
```

证书流程统一：在 Setup 扫描公开 CA 二维码 → 打开公开 CA 页面
（`http://<LAN IP>:8090/`）→ 下载 `ca.crt` → 在手机上手动安装并信任（iOS 描述文件 +
证书信任设置；Android 用户 CA 位于 受信任的凭据 → 用户）。切勿分享 `ca.key`、私钥或
peer 配置/QR。Gateway 不会解密 UDP、QUIC 或 DNS，无法拦截证书固定应用，也不会在
Wi-Fi/IP 变化后自动重配网络。详见 [Gateway 指南](docs/gateway-beta.md)、
[兼容/迁移/回滚矩阵](docs/gateway-compatibility-migration.md) 和
[社区发布说明](docs/gateway-release-notes.md)。

## 常用命令

| 命令 | 用途 |
| --- | --- |
| `proxybot start` | 启动显式 HTTP 代理和 Web UI。支持 `--no-open`、`--lan-ip`、`--proxy-port`、`--web-port`、`--ca-port` 和 `--data-dir`。 |
| `proxybot gateway start \| stop \| status` | 管理 macOS Gateway Beta。 |
| `proxybot gateway install-service \| uninstall-service` | 安装或移除仅显式启动的 LaunchDaemon。 |
| `proxybot rules path \| show \| reset` | 查看或重置应用归类规则。 |
| `proxybot update [--version X]` | macOS：下载、校验并替换 CLI 二进制文件。 |
| `proxybot uninstall [--purge] [--yes]` | macOS：移除二进制文件，并可选删除抓包数据和匹配的已信任 CA。 |
| `proxybot list` | 输出完整命令参考，包括诊断工具。 |

## 数据与 CA

```text
macOS:   ~/Library/Application Support/ProxyBot/
Windows: %LOCALAPPDATA%\ProxyBot\
```

该数据目录是 **Lite 与 Desktop 共用的正式产品 profile**。它是单写者 profile，
包含 `ca.key`、`ca.pem`、`history.sqlite`、两端共用的规则 `rules/apps.yaml`、
`rules/passthrough.txt`、共享 Gateway/WireGuard 状态，以及运行时控制文件
`profile.lock` 和 `profile.json`。Desktop 使用同一个默认目录，没有单独的产品
profile。切换客户端请停止一端再启动另一端：两端复用同一 CA、历史和规则，手机
无需重新安装 CA。两端都报告当前 profile 路径和公开 CA SHA-256 指纹（Lite CLI
`start` 打印 `CA SHA-256`；Desktop Setup 显示 `profile path=... · CA SHA-256=...`）。

Lite 仍可用 `--data-dir <dir>` 或 `PROXYBOT_DATA_DIR`，Desktop 可用
`PB2_DATA_DIR` 或 `PROXYBOT_DATA_DIR` 显式指定隔离测试/开发 profile。操作系统
文件锁保证独占单写者所有权：Lite 与 Desktop 并发启动时只有一个成功，另一个
明确失败并显示占用客户端/版本（Lite 还会显示现有 UI URL），不会打开
SQLite/CA/监听器。同一时刻不支持只读附着或自动迁移所有权；需要并行多个实例时
请为每个实例指定不同的隔离目录。所有权以 OS 文件锁为准，正常退出或崩溃后自动
释放；数据库写入前会先协商 schema 代际与读写兼容性。旧独立 profile 不会被自动
导入、合并或信任，`ca.key` 也绝不会被复制。Lite 默认 `uninstall` 保留 profile
数据；`--purge` 是显式删除，且当 Lite/Desktop 仍占用 profile 时拒绝执行。
Desktop 卸载只移除 `ProxyBot.app`。详见
[共享 profile、CA、迁移与卸载策略](docs/profile-sharing.md)与
[profile 租约、发现与 schema 协议](docs/profile-lease-protocol.md)。
切勿分享 `ca.key`、抓取到的负载或访问令牌。

CA 信任关系保存在数据目录之外，例如 macOS 钥匙串、iOS 描述文件或 Android
用户信任。在 Android 上，用户 CA 信任取决于客户端，部分浏览器/系统工具/固定
证书 App 仍可能告警或失败；见上方 **Android HTTPS / 用户 CA 说明**。在 macOS
上，`proxybot uninstall --purge --yes` 会从匹配的钥匙串中删除已验证的 ProxyBot
CA，但手机上的描述文件和信任设置需要手动移除。从系统钥匙串删除证书可能需要
`sudo`。

## 状态与限制

- **最新已发布 CLI：** **2.3.0**，提供 macOS arm64/x64 和 Windows x64 发布包
  （[Release](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.0)，
  [说明](docs/gateway-release-notes.md)）。它是包含 M1 逐类流证据、Lite/Desktop
  共享 profile 和 Rust WireGuard Gateway RC opt-in 的未签名社区版；历史 2.2.0
  及更早版本保持不变。Gateway 保持 Beta，旧默认/回退仍为
  SingBox Beta 兼容；物理 WireGuard 矩阵未完成，不声称 Apple 签名/公证或
  Gatekeeper 通过。详见 [Gateway 社区发布说明](docs/gateway-release-notes.md)
  和 [changelog](minimal/CHANGELOG.md)。
- **HTTP 代理**是受支持的核心模式，只能捕获遵循代理配置的应用。使用证书固定的
  应用可能拒绝拦截，可将其加入直通列表。
- **Windows x64**提供 CLI、显式 HTTP 代理、Web UI、规则和 HAR 导出，但尚未完成
  物理设备验收；托管 CI 不等同于实机验证。
- **Gateway Beta**仅支持 macOS，并存在额外的路由与兼容性限制，不属于核心 HTTP
  代理的支持承诺。
- **签名/分发：** 开源社区版，不上架 Apple App Store（ADR-0020）。已发布
  2.0.0/2.1.1/2.2.0/2.3.0 社区 macOS 包均为 **unsigned / 未 Developer ID 签名 /
  未公证** 产物；release workflow 不要求 Apple 凭据，也不执行 Developer
  ID/公证/staple/Gatekeeper 验证或 ad-hoc 签名步骤（arm64 链接器 ad-hoc 链接
  签名属于工具链行为，不是 Apple 签名）。Gatekeeper 可能按下载路径/策略警告
  或阻止；不声称 Apple 已签名/公证/Gatekeeper 通过。
- **原生桌面（Rune）：** 纯 Rust 客户端使用共享的
  `proxybot-engine`/`proxybot-core`，提供 Traffic、Devices、Gateway 和 Setup
  页面，以及 typed Tokio bridge 和有界缓存。`minimal/`、core 与 engine 均不依赖
  Rune。未签名的 macOS arm64 开源社区 Preview 已发布为
  [`desktop-v0.0.2-preview.2`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.2)，
  内置 Lite 2.3.0 sidecar；
  Windows x64 仅完成编译验证。签名/公证稳定版、
  物理 OS 输入与无障碍验证、特权 Gateway 验证均不在已交付声明范围内。详见
  应用内提供醒目的中文 **使用指南/开始使用**（顶栏按钮、首次打开卡片、Setup/Gateway
  入口），动态显示真实局域网 IP/端口、CA 页面/证书状态与 Gateway 状态。详见
  [desktop/README.md](desktop/README.md)、[Desktop 发布说明](docs/desktop-release-notes.md)、
  [桌面壳契约](docs/desktop-shell-contract.md)
  和 [桌面 Traffic 契约](docs/desktop-traffic-contract.md)。

完整支持边界见[状态说明](docs/status.md)和[发布检查清单](docs/release-checklist.md)。

## Roadmap

Roadmap 用于说明已交付范围和后续可能推进的工作，不构成带日期的发布承诺。
支持边界和证据仍以[状态说明](docs/status.md)为准。

| 领域 | 当前状态 | 下一步 / 探索中 |
| --- | --- | --- |
| Core CLI 与 Web UI | 已具备 Rust MITM 代理、实时 UI、SQLite 历史、WebSocket/TLS 诊断、规则以及 HAR/cURL 导出。`minimal-v2.3.0` 已作为未签名社区版发布，并通过机主确认的 T14 最终恢复门禁。 | 维护与发布反馈修复；没有计划中的不兼容协议变更。 |
| Gateway（macOS Beta） | Rust 原生 WireGuard Release Candidate 为 opt-in；SingBox Beta 兼容保持默认和显式回退。两者共用全主机后端 lease；M1 发布逐类 TUN/原生 WireGuard L3/L4 观测、无负载流证据、IPv4/IPv6 转发证明与条件明文边界。 | Gateway GA 或默认切换仅是未来候选：仍需物理 iPhone/Android/桌面 WireGuard 证据、长稳/安全结果和特权环境验证。不承诺 GA 日期。 |
| 原生桌面（Rune） | macOS arm64 未签名社区 [`desktop-v0.0.2-preview.2`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.2) 已发布，带 ad-hoc 完整性签名、内置 Lite 2.3.0 Gateway sidecar、共享 profile/CA/历史/规则和应用内使用指南。Windows x64 仅完成编译验证。 | 根据用户反馈硬化 Preview；Windows 运行时/打包、签名稳定版以及物理 OS 输入与无障碍验证留待后续。 |
| 共享引擎与本地服务 | Lite 与 Desktop 共用同一默认产品 profile/CA/历史/规则（`~/Library/Application Support/ProxyBot`、`%LOCALAPPDATA%\ProxyBot`）及 `proxybot-core`/`proxybot-engine`；同一时刻由操作系统锁保证单客户端写者，支持 v2 发现（客户端与公开 CA 指纹）、顺序切换和显式隔离 `data-dir`。Preview 使用进程内嵌 engine。 | 探索带认证的本地 engine 服务，让 Lite 与 Desktop 同时附着。该能力属于后续 v0.2 候选，尚未排期。 |
| 抓包扩展能力 | 当前支持抓包、规则、直通、导出和诊断工具。 | 规则动作、rewrite、mock、replay 和 addon hooks 仍是 Gateway 之后的 backlog 候选。 |

## 开发

```bash
sh minimal/dev-run.sh start          # 构建并运行 HTTP 代理
sh minimal/dev-install.sh            # 构建并安装到 ~/.local/bin
cargo test --manifest-path minimal/Cargo.toml
sh minimal/package.sh                # 构建本地发布包
sh minimal/rc-smoke-test.sh          # 全新安装、HTTP/HTTPS 和卸载冒烟测试
```

## 文档

- [CLI 参考与平台说明](minimal/README.md)
- [Profile 租约、发现与 schema 协议](docs/profile-lease-protocol.md)
- [Rune 桌面壳契约（PB2-D3）](docs/desktop-shell-contract.md)
- [Rune 桌面 Traffic 契约（PB2-D4）](docs/desktop-traffic-contract.md)
- [Gateway Beta](docs/gateway-beta.md)
- [Gateway 社区发布说明](docs/gateway-release-notes.md)、[开源交付收口报告](docs/status/2026-12-27-gateway-opensource-closure.md) 与 [依赖/许可证审计](docs/legal/gateway-dependency-audit.md)（Beta/RC 发布边界；披露许可证文本未知项；非法律意见）
- [ADR-0020：开源社区分发与 Gateway Beta/RC 决策](docs/adr/0020-open-source-community-and-gateway-beta.md)
- [状态与已知限制](docs/status.md)
- [架构决策](docs/adr/README.md)
- [Rune 原生桌面 Preview 发布说明](docs/desktop-release-notes.md)
- [第三方组件与分发说明](docs/legal/sing-box.md)

## 许可证

ProxyBot 基于 [MIT License](LICENSE) 发布。Gateway Beta 使用用户单独安装且未经
修改的 GPL-3.0 `sing-box`，ProxyBot 不分发或再分发该程序。详见
[minimal/THIRD_PARTY.md](minimal/THIRD_PARTY.md) 和
[docs/legal/sing-box.md](docs/legal/sing-box.md)。
