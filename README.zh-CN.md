# ProxyBot

[English](README.md) | **简体中文**

[![Minimal CLI CI](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml/badge.svg)](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest CLI release](https://img.shields.io/github/v/release/mbpz/proxybot?filter=minimal-v*&label=cli)](https://github.com/mbpz/proxybot/releases)

ProxyBot 是一款面向移动端和测试设备的开源社区版轻量级 MITM 流量调试工具
（不上架 Apple App Store）。一个 Rust 二进制文件同时提供显式 HTTP 代理、本地
Web UI、本地生成的 CA，以及可选的 macOS Gateway Beta（Rust 原生 WireGuard-first；
显式 SingBox Beta 兼容路径使用单独安装的 GPL-3.0 sing-box，绝不捆绑在发布包中）。
macOS 社区发布包均为 **unsigned / 未 Developer ID 签名 / 未公证**（ADR-0020）。

**即将发布的版本：** 源码版本 **2.2.0** 已为即将生成的 `minimal-v2.2.0` tag/CI
发布准备，包含 Rust WireGuard Gateway RC；在监督创建 tag 并由 CI 发布之前，
最新**已发布**版本仍为 **2.1.1**（其 tag 早于 Rust WireGuard Gateway 代码）。

请仅在你拥有或获准测试的设备、应用和网络上使用 ProxyBot。抓包流量、私钥和
证书均属于敏感信息。

## 功能

- **HTTP/HTTPS 抓包** — 为 macOS 和 Windows x64 提供显式代理，无需管理员权限。
- **实时 Web UI** — 实时请求列表、按方法/状态/来源筛选、解密后的请求和响应头与
  Body、WebSocket 帧，以及 TLS/SNI 诊断。
- **抓包工具** — SQLite 历史记录、按当前窗口或精确主机导出 HAR，以及在 macOS
  上复制为 `sh`/`zsh` 可用的 cURL 命令。
- **规则** — 通过可编辑的 YAML 按域名后缀归类应用，并提供固定证书应用的直通列表。
- **Gateway Beta** — 仅支持 macOS 的透明 Gateway；Rust 原生 WireGuard RC opt-in 路径
  不需要 root/TUN/pf/sing-box，显式 SingBox Beta 兼容路径保留 TUN + 外置 GPL-3.0
  sing-box 边界，发布包不捆绑 sing-box 二进制或源码。

## 安装

**macOS** — 下载匹配的发布包，校验 SHA-256，并安装到 `~/.local/bin`：

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version
```

最新**已发布**的 **2.1.1** 是用于显式 HTTP 代理的未签名社区版，其 tag（`5eba36e`）
早于 Rust WireGuard Gateway 实现。源码版本 **2.2.0** 已为即将生成的
`minimal-v2.2.0` tag/CI 发布准备，包含 Rust WireGuard Gateway RC；在发布之前，
可先从当前源码构建并安装未签名社区包：

```bash
sh minimal/package.sh
(cd minimal/dist && shasum -a 256 -c proxybot-min-*-apple-darwin.tar.gz.sha256)
PROXYBOT_LOCAL_ARCHIVE="$PWD/minimal/dist/$(ls minimal/dist | grep 'proxybot-min-.*\.tar\.gz$' | head -1)" \
  PROXYBOT_PREFIX="$HOME/.local/bin" sh minimal/install.sh
proxybot --version                     # 源码构建：proxybot 2.2.0
```

这些产物是 **unsigned 社区构建**：不要求也不声称 Developer ID 签名、公证、
staple 或 Gatekeeper 验证。arm64 上 Rust 链接器可能附带 ad-hoc 链接签名
（不是 Apple 签名）；Gatekeeper 可能按下载路径/策略警告或阻止，请勿关闭
Gatekeeper。详见 [Gateway 社区发布说明](docs/gateway-release-notes.md)。

**Windows x64** — 从[最新 Release](https://github.com/mbpz/proxybot/releases)下载
ZIP 和 `.sha256`，校验后解压，并运行 `proxybot.exe start`。完整 PowerShell
命令见 [Windows 安装说明](minimal/README.md#windows-x64)。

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

1. 将测试设备连接到同一网络，把 HTTP 代理设为 `<LAN IP>:8088`。
2. 在设备上打开 `http://<LAN IP>:8090/` 并安装 ProxyBot CA。
3. iOS 还需在 **Settings → General → About → Certificate Trust Settings** 中
   开启完全信任；Android 则将其安装为用户 CA。
4. 访问 `https://example.com`，请求会出现在 **Live** 标签页中。

显式代理不会修改宿主机的路由。ProxyBot 停止后，只影响配置了该代理的应用。

## Web UI

- **Live** — 查看请求，按应用、主机、路径、方法、状态或来源筛选，并打开解密后的
  请求/响应详情。
- **WebSocket** — 按主机查看捕获的 WebSocket 帧。
- **TLS** — 查看被拦截的 SNI 尝试、直通状态，以及握手失败的排查提示。
- **Rules** — 编辑应用归类规则，保存后立即重新加载。
- **Setup** — 查看代理与 CA 配置说明，下载 CA 或扫描二维码。

## Gateway Beta（macOS）

Gateway 仅支持 macOS，适合无法使用 HTTP 代理的设备或应用。**MIN-26 决策
（ADR-0020，2026-12-27）：Gateway 保持 Beta；WireGuard 保持 Release Candidate
opt-in；旧默认 `gateway start` 仍为 SingBox Beta 兼容；不做 GA/默认切换，也不
声称稳定版 Gateway Release。** 物理 iPhone/Android/桌面 WireGuard 矩阵证据
仍缺失（MIN-24 未覆盖；社区 Preview 建议标 Canceled/非阻塞，不声称真机验收）。

- **WireGuard（Release Candidate，opt-in）**：显式
  `--transport wireguard`；不需要 root/TUN/pf/launchd/sing-box。
- **SingBox Beta 兼容**：旧默认；需要 root/TUN/pf 及用户自行提供、经
  `-tags with_gvisor` 构建的 sing-box v1.14.4 兼容二进制（ProxyBot 不捆绑）。
  显式 `--transport singbox` 保持为回退/回滚路径。

源码版本 **2.2.0**（为即将生成的 `minimal-v2.2.0` 准备）包含 Rust WireGuard
Gateway RC；已发布 2.1.1 早于 Gateway 代码。在监督打 tag 并由 CI 发布未签名
2.2.0 资产前，请从当前源码构建/安装。

```bash
# 终端 1：普通用户启动本地 HTTP 代理/捕获入口
proxybot start --no-open

# WireGuard Release Candidate opt-in（无需 root/TUN/pf/sing-box）
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway status
proxybot gateway stop                # 释放 daemon/lease/端口；设备 Wi-Fi 恢复自动

# 回退/回滚：显式 SingBox Beta 兼容（root + 外部 sing-box）
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
sudo proxybot gateway stop
proxybot gateway doctor
```

WireGuard 模式下在设备导入一次性 WireGuard 配置/QR；SingBox 模式下将设备
Wi-Fi **网关**设为 Mac 局域网 IP 并关闭 HTTP 代理。Gateway 停止后请将设备
恢复为自动获取网络配置。切换后端会保留 WireGuard peers、设备登记和 SQLite
抓包历史。Gateway 不会解密 UDP、QUIC 或 DNS，无法拦截证书固定应用，也不会
在 Wi-Fi/IP 变化后自动重配网络。详见 [Gateway 指南](docs/gateway-beta.md)、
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

数据目录是一个单写者 **profile**，包含 `ca.key`、`ca.pem`、`history.sqlite`、
`rules/`，以及运行时控制文件 `profile.lock` 和 `profile.json`。可使用
`--data-dir <dir>` 或 `PROXYBOT_DATA_DIR` 覆盖。对同一 profile 再次执行
`proxybot start` 会明确失败（显示占用者版本/现有 UI URL 和切换 `--data-dir`
提示），不会共享或抢占 profile；需要在同一主机并行运行多个实例时请为每个实例
指定不同的 `--data-dir`。所有权以操作系统文件锁为准，正常退出或崩溃后自动释放；
数据库写入前会先协商 schema 代际与读写兼容性。详见
[profile 租约、发现与 schema 协议](docs/profile-lease-protocol.md)。
切勿分享 `ca.key`、抓取到的负载或访问令牌。

CA 信任关系保存在数据目录之外，例如 macOS 钥匙串、iOS 描述文件或 Android
用户信任。在 macOS 上，`proxybot uninstall --purge --yes` 会从匹配的钥匙串中
删除已验证的 ProxyBot CA，但手机上的描述文件和信任设置需要手动移除。从系统
钥匙串删除证书可能需要 `sudo`。

## 状态与限制

- **最新已发布版本：** ProxyBot CLI **2.1.1**，提供 macOS arm64/x64 和 Windows
  x64 发布包（[发布说明](docs/status/2026-12-26-release-2.1.1.md)）。
  **即将准备的版本：** 源码 **2.2.0** 对应 `minimal-v2.2.0`（未签名社区版，
  包含 Rust WireGuard Gateway RC opt-in；Gateway 保持 Beta，旧默认为 SingBox
  Beta 兼容；物理矩阵未完成；不声称 Apple 签名/公证/Gatekeeper）；tag/CI 发布
  由监督执行，尚未发生。详见 [Gateway 社区发布说明](docs/gateway-release-notes.md)
  和 [2.2.0 changelog](minimal/CHANGELOG.md)。
- **HTTP 代理**是受支持的核心模式，只能捕获遵循代理配置的应用。使用证书固定的
  应用可能拒绝拦截，可将其加入直通列表。
- **Windows x64**提供 CLI、显式 HTTP 代理、Web UI、规则和 HAR 导出，但尚未完成
  物理设备验收；托管 CI 不等同于实机验证。
- **Gateway Beta**仅支持 macOS，并存在额外的路由与兼容性限制，不属于核心 HTTP
  代理的支持承诺。
- **签名/分发：** 开源社区版，不上架 Apple App Store（ADR-0020）。已发布
  2.0.0/2.1.1 及即将发布的 2.2.0 社区 macOS 包均为校验和验证的 **unsigned / 未 Developer ID
  签名 / 未公证** 产物；release workflow 不要求 Apple 凭据，也不执行 Developer
  ID/公证/staple/Gatekeeper 验证或 ad-hoc 签名步骤（arm64 链接器 ad-hoc 链接
  签名属于工具链行为，不是 Apple 签名）。Gatekeeper 可能按下载路径/策略警告
  或阻止；不声称 Apple 已签名/公证/Gatekeeper 通过。
- **原生桌面壳（Rune，PB2-D0 / PB2-D3 / MIN-32/43/47/34）：** 固定 Rune 版本的
  D3 生产壳已接入真实 `proxybot-engine`/`proxybot-core` 后端、D2 profile lease
  全生命周期、真实 SQLite/CA/监听端口、typed Tokio bridge 与入场性能门禁，并已合入
  `main`。桌面壳仍独立于发布应用，`minimal/`、core 与 engine 均不依赖 Rune；
  `desktop/Cargo.toml`/lock 包含允许的本地 `proxybot-core`/`proxybot-engine` path
  依赖并刷新 pin 锁哈希，Rune 固定 rev/features 未变。本地 macOS arm64 发布性能
  预算通过；Windows 真窗口、物理 OS IME/Cmd/VoiceOver、分发签名/公证及最终打包
  仍为 BLOCKED 或未验证。详见
  [desktop/README.md](desktop/README.md)、[桌面壳契约](docs/desktop-shell-contract.md)、
  [桌面 Traffic 契约](docs/desktop-traffic-contract.md)
  和 [ADR-0019](docs/adr/0019-rune-native-ui-feasibility.md)。PB2-D4 Traffic
  切片（MIN-37）已验收并合入 `main@528afb3`，包含 typed 查询/详情/导出、过滤、
  实时冻结缺口规则、有界详情缓存与通过的 10 万历史基准。PB2-D5
  Devices/Gateway/Setup 切片（MIN-36）已合入 `main@1d9dcb4`，接入真实
  EngineBackend 命令、一次性 peer 交付/QR 卫生与原生 Rune 页面；真实特权 Gateway
  start/stop 与物理设备验证仍需外部环境。

完整支持边界见[状态说明](docs/status.md)和[发布检查清单](docs/release-checklist.md)。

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
- [Gateway 社区发布说明](docs/gateway-release-notes.md)、[开源交付收口报告](docs/status/2026-12-27-gateway-opensource-closure.md) 与 [依赖/许可证审计](docs/legal/gateway-dependency-audit.md)（无新 tag/Release；披露 6 个 UNKNOWN 许可文本；非法律意见）
- [ADR-0020：开源社区分发与 Gateway Beta/RC 决策](docs/adr/0020-open-source-community-and-gateway-beta.md)
- [状态与已知限制](docs/status.md)
- [架构决策](docs/adr/README.md)
- [第三方组件与分发说明](docs/legal/sing-box.md)

## 许可证

ProxyBot 基于 [MIT License](LICENSE) 发布。Gateway Beta 使用用户单独安装且未经
修改的 GPL-3.0 `sing-box`，ProxyBot 不分发或再分发该程序。详见
[minimal/THIRD_PARTY.md](minimal/THIRD_PARTY.md) 和
[docs/legal/sing-box.md](docs/legal/sing-box.md)。
