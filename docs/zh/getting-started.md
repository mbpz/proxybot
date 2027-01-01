# 快速开始

本指南覆盖默认支持的显式 HTTP 代理路径，以及可选的 macOS Gateway Beta 路径。
默认显式代理不需要管理员权限，也不会修改宿主机的路由。

## 环境要求

- macOS（Apple Silicon 或 Intel）或 Windows x64。
- 与电脑处于同一 Wi‑Fi 的测试 iPhone/Android 设备。
- 安装不需要 Rust、Node 或 Python 工具链。

## 平台状态

| 平台 | 最新已发布版本 | 发布验证 | 实机验收 |
| --- | --- | --- | --- |
| macOS arm64/x64 | **2.3.0** 归档（`minimal-v2.3.0`） | `minimal-v2.3.0` 于 2027-01-01T06:58:33Z 发布（GitHub Release `ProxyBot CLI v2.3.0`；含 macOS arm64/x64、Windows x64 ZIP、校验和、install/uninstall、manifest 与 unsigned 报告）。历史 2.1.1 CI run `51889312128` / release run `51890630390` 记录仍保留。 | 2.1.1 历史证据：GitHub-hosted 干净 ARM64 VM 安装/系统钥匙串信任 **PASS=87/0**（非物理 Mac）；隔离本机 0.1.13→2.1.1 升级 100/100 + fresh 32/32；真实 Mi 10 显式代理（用户 CA/Chrome，MIUI 限制保留）。2.3.0 未重新执行物理设备矩阵；物理 Mac 交互 Gateway 仍待验证；社区包 unsigned（不声称 Apple 签名/Gatekeeper）；Intel 实机线 Canceled（MIN-10，未通过）。 |
| Windows x64 | **2.3.0** ZIP（`minimal-v2.3.0`） | `minimal-v2.3.0` 包含 `proxybot-min-x86_64-pc-windows-msvc.zip` 及 `.sha256`（unsigned 社区版，不声称 Authenticode）。历史 2.1.1 CI run `51889312128` 通过测试、打包、Web/CA/HTTP 冒烟。 | Canceled — 硬件不可用（MIN-9，未通过）；未做实机代理/CA/防火墙检查，2.3.0 未在 Windows 实机测试。 |

**最新已发布版本是 2.3.0**（`minimal-v2.3.0`，GitHub Release `ProxyBot CLI v2.3.0`，
2027-01-01T06:58:33Z 发布；annotated tag `minimal-v2.3.0` -> `b2e2b32`），提供
macOS arm64/x64 与 Windows x64 包。它是包含 M1 逐类 L3/L4 流证据、Lite/Desktop
共享 profile 和 Rust WireGuard Gateway Release Candidate opt-in 的未签名开源社区版；Gateway 保持 Beta，旧默认/回退为 SingBox
Beta 兼容；物理 iPhone/Android/桌面 WireGuard 矩阵未完成；不声称 Apple Developer
ID、公证或 Gatekeeper。历史 **2.1.1**（`minimal-v2.1.1` -> `5eba36e`）早于 Rust
WireGuard Gateway 代码并保持不变；发布说明见
`docs/status/2026-12-26-release-2.1.1.md`。2.1.1 的托管 CI 与实机验收属于历史
证据，不代表 2.3.0 物理矩阵已重新执行。

上述已发布 **2.3.0** 产物是 Lite CLI。Desktop
`desktop-v0.0.2-preview.2` 是独立的 **unsigned Preview** GitHub prerelease（只有
ad-hoc 完整性签名；未 Developer ID 签名、未公证，不是 stable/GA，也不声称 Apple
信任），并内置同一提交的 Lite 2.3.0 Gateway sidecar。

托管 CI 运行在托管 runner 上，不等同于实机验收。

## macOS 安装

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version                     # 预期：proxybot 2.3.0
```

安装脚本会校验发布归档 SHA-256，默认安装到 `~/.local/bin`。如需加入 PATH：

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
source ~/.zshrc
```

需要可复现版本时可固定 `PROXYBOT_VERSION=2.3.0`：

```bash
PROXYBOT_VERSION=2.3.0 sh minimal/install.sh
```

从源码构建（源码版本 2.3.0 包含 Rust WireGuard Gateway RC）：

```bash
sh minimal/package.sh
(cd minimal/dist && shasum -a 256 -c proxybot-min-*-apple-darwin.tar.gz.sha256)
PROXYBOT_LOCAL_ARCHIVE="$PWD/minimal/dist/$(ls minimal/dist | grep 'proxybot-min-.*\.tar\.gz$' | head -1)" \
  PROXYBOT_PREFIX="$HOME/.local/bin" sh minimal/install.sh
proxybot --version
# 或开发构建/安装：
sh minimal/dev-install.sh
```

macOS 社区产物均为 **unsigned / 未 Developer ID 签名 / 未公证**（ADR-0020），
不声称 Apple 签名/Gatekeeper。arm64 上 Rust 链接器可能附带 ad-hoc 链接签名
（不是 Apple 签名）；Gatekeeper 可能按下载路径/策略警告或阻止。详见
[Gateway 社区发布说明](../gateway-release-notes.md)。

## Windows x64 安装

已发布 **2.3.0**（`minimal-v2.3.0`）包含
`proxybot-min-x86_64-pc-windows-msvc.zip` 及 `.sha256`（unsigned 社区版，不声称
Authenticode）。Windows x64 实机线（MIN-9）因硬件不可用已取消——未通过且不再列为
待做；2.3.0 未在 Windows 实机测试。用 PowerShell：

```powershell
$zip = 'proxybot-min-x86_64-pc-windows-msvc.zip'
$expected = (Get-Content "$zip.sha256").Split(' ')[0]
if ((Get-FileHash -Algorithm SHA256 $zip).Hash -ne $expected) { throw 'Checksum mismatch' }
Expand-Archive $zip -DestinationPath "$env:LOCALAPPDATA\Programs\ProxyBot" -Force
& "$env:LOCALAPPDATA\Programs\ProxyBot\proxybot.exe" start
```

Windows 防火墙询问时允许专用网络。Windows 构建仅实现显式 HTTP 代理模式。托管 CI
不等同于实机验收：设备代理、CA 页面信任、HTTPS 抓包、防火墙提示与卸载路径未在
真实 Windows 机器验证。数据保存在 `%LOCALAPPDATA%\ProxyBot`。

## 启动捕获

```bash
proxybot start
```

CLI 会打印：

```text
Web UI          http://127.0.0.1:8899
Explicit proxy  <电脑局域网 IP>:8088
CA page         http://<电脑局域网 IP>:8090/
```

Web UI 仅监听回环地址；CA 页面与代理可在局域网访问。

## 连接设备（仅 Wi‑Fi 设置）

普通流程只修改手机 Wi‑Fi 设置，不需要 WireGuard 客户端或 VPN App。证书流程统一为：
**Web UI Setup 显示公开 CA 二维码 → 手机扫码打开公开 CA 页面 → 下载 `ca.crt` →
手动安装并信任**。二维码只编码 `http://<电脑局域网 IP>:8090/`，绝不包含 `ca.key`、
peer 配置或 secret。

1. 将手机连接到与电脑相同的 Wi‑Fi。
2. 在本地 Web UI **Setup** 中显示**公开 CA 二维码**，用手机相机扫码；手机打开由
   电脑提供的公开 CA 页面（`http://<电脑局域网 IP>:8090/`）。
3. 点击 **下载 CA 证书**，然后手动安装并信任：
   - iOS：设置 → 通用 → VPN 与设备管理 → 安装描述文件；再进入 设置 → 通用 →
     关于本机 → 证书信任设置，对“ProxyBot Local CA”开启完全信任。
   - Android（Xiaomi/MIUI Android 13 实测路径）：设置 → 安全 → **更多安全设置** →
     加密与凭据 → 安装证书 → CA 证书；在 受信任的凭据 → 用户 中确认出现
     “ProxyBot Local CA”（其他厂商菜单名称可能不同）。Android 7+ 用户 CA 只对愿意
     信任它的客户端生效；MIUI/OEM 浏览器、系统工具和证书固定 App 可能告警或失败。
     不要关闭安全警告，也不要 root 手机。
   - 只传输公开 `ca.crt`；切勿分享 `ca.key`、私钥或 peer 配置/QR。设备代理不需要
     宿主机系统信任 CA。
4. 选择一种仅通过 Wi‑Fi 设置的接入方式：
   - **显式 HTTP 代理（默认，无需管理员）：** 手机 Wi‑Fi → 配置代理 → 手动 →
     服务器 `<电脑局域网 IP>:8088`，保持路由器/网关与 DNS 不变，并保持 IP 设置为
     DHCP/自动。
   - **可选 Wi‑Fi-only Gateway（macOS Beta，透明 SingBox/TUN/pf）：** 手机 Wi‑Fi
     在 Xiaomi/MIUI Android 13 实测进入 Wi‑Fi 详情 → **IP 设置 → 静态**，填写同网段
     且未被占用的手机 IP，**路由器/网关**设为 `<电脑局域网 IP>`，**DNS** 填原路由器/
     DHCP 下发的值，**HTTP 代理设为关闭**、**VPN 关闭**（其他 Android 菜单可能不同；
     手机侧无需 root/ADB，也不需要改路由器）；测试后把 IP 设置改回 **DHCP/自动**并确认
     联网恢复。这是唯一的普通 Wi‑Fi-only 网关路径，不使用 WireGuard。它需要 macOS
     root/TUN/pf，以及单独安装、未修改、以 `-tags with_gvisor` 构建的 GPL-3.0
     sing-box（ProxyBot 不捆绑且不自提权）。启动前先在本地 Web UI 运行
     `proxybot gateway doctor`；blocked/warning/unknown 均不视为 ready。若手机无法
     设置 Wi‑Fi 网关或 Mac 前提不满足，改用显式 HTTP 代理。

## 验证 HTTPS

打开 `https://example.com` 并查看 Live 标签页。出现包含 URL、方法和状态的真实请求行
才表示 MITM 路径有效；仅有 TLS/SNI 行不算成功。

如果设备无法访问 CA 页面：

- 确认设备与电脑在同一局域网；
- 检查宿主机防火墙；
- 避免访客/AP 隔离的 Wi‑Fi；
- 先在电脑上验证 CA 页面：
  ```bash
  curl -I "http://<电脑局域网 IP>:8090/"
  ```

## 停止与恢复

1. 手机 Wi‑Fi 的 HTTP 代理恢复为关闭/自动。若使用了 Wi‑Fi-only Gateway，把 Wi‑Fi
   IP 设置恢复 DHCP/自动、路由器/网关恢复自动，并保持 HTTP 代理关闭。
2. **MIUI 旧代理缓存：** 若在 Xiaomi/MIUI 的 Wi‑Fi 把代理设为“无/关闭”后，系统仍把
   网络验证或流量发往旧代理（仅切换 Wi‑Fi 可能无效），请重启手机清除缓存代理，再
   确认正常浏览恢复。
3. 若 Gateway 正在运行，先在 Mac 停止 Gateway（`sudo proxybot gateway stop`），再
   用 Ctrl+C 停止 ProxyBot。
4. 确认正常浏览可用。
5. 不再需要时，从手机信任库移除“ProxyBot Local CA”（iOS 描述文件/信任设置；Android
   受信任的凭据 → 用户）。

## Gateway Beta

Gateway 仅支持 macOS，是独立的 **Beta** 路径。按
[ADR-0021](../adr/0021-wifi-only-gateway-and-ca-onboarding.md)，普通 Wi‑Fi-only
网关**只支持**透明 SingBox/TUN/pf 路径：Xiaomi/MIUI Android 13 实测进入 Wi‑Fi 详情
→ IP 设置 → 静态，填同网段且未被占用的手机 IP，路由器/网关 = Mac 可达 LAN IP，
DNS = 原路由器/DHCP 下发的值，HTTP 代理 = 关闭、VPN = 关闭（其他 Android 菜单可能
不同）；测试后恢复 DHCP/自动并确认联网恢复；显式 HTTP 代理只需手动 HTTP 代理并保持
DHCP/自动。它需要 macOS root/TUN/pf，以及单独安装、
未修改、以 `-tags with_gvisor` 构建的 GPL-3.0 sing-box；ProxyBot 不捆绑或分发该
sing-box，也不自提权。先运行 `proxybot gateway doctor`，blocked/warning/unknown
不视为 ready；不可用时回退显式 HTTP 代理。

WireGuard 是 VPN 协议，**不是** Wi‑Fi-only 网关：手机必须运行 WireGuard 客户端、
导入 peer 配置/QR 并启用 VPN 隧道。它仅作为普通流程之外的明确高级/开发者 opt-in
保留；不需要 root/TUN/pf/sing-box。默认 `gateway start` 仍是透明 SingBox 路径
（Beta），只有显式 `--transport wireguard` 才选择 WireGuard。不声称 GA、默认切换或
物理设备验收。已发布 `minimal-v2.3.0` 包含 Gateway 代码；历史 2.1.1 早于它。详见
[Gateway Beta EN](../gateway-beta.md)、[Gateway 社区发布说明](../gateway-release-notes.md)。

## 更新/卸载

以下命令仅 macOS。Windows 请先停止 ProxyBot，再删除解压目录；只有希望删除历史、
规则和本地 CA 时才删除 `%LOCALAPPDATA%\ProxyBot`。设备 CA 需另行移除。

```bash
proxybot update
proxybot uninstall              # 提示是否删除数据及已信任 CA
proxybot uninstall --purge --yes
```

卸载二进制不会删除系统信任的 CA；请在钥匙串/iOS 设置中另行移除。
