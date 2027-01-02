# ProxyBot 使用手册

ProxyBot 只安装在一台**主机电脑**上。手机、平板和其他电脑都是客户端，不需要安装 ProxyBot。

这本手册先帮你选对模式，再给出完整步骤。**第一次使用请走 HTTP 代理模式；HTTP 代理中看不到目标应用时，再使用 Gateway 模式。**

## 1. 先选一种模式

| 你的目标 | 应该选 | 客户端要改什么 |
| --- | --- | --- |
| 调试网站、接口、移动应用或 WebSocket，应用会读取 HTTP 代理 | **HTTP 代理模式**，默认选择 | 只填代理地址；IP、网关和 DNS 保持自动 |
| 应用在 HTTP 代理中完全没有记录、设备没有代理选项，或要让一台测试设备上的多个应用经过主机 | **Gateway 模式**，macOS Beta 回退方案 | 把 IPv4 默认网关改为主机，并关闭代理和 VPN |

!!! warning "Gateway 不是“更强”的默认模式"
    Gateway 当前只适用于 macOS 主机，还需要管理员权限、TUN/pf 和外部 `sing-box`。它不能解密 UDP、QUIC 或 DNS，也不能绕过证书固定。能使用 HTTP 代理时，不要切换 Gateway。

同一个客户端不要同时配置 HTTP 代理和 Gateway。下面的 Gateway 步骤明确要求代理与普通 VPN 关闭。

## 2. 在主机上安装一种版本

Lite 和 Desktop 任选一种，不需要同时安装。它们共用相同的 CA、历史、规则和 profile，但同一时刻只能由一端使用。

| 主机情况 | 建议选择 |
| --- | --- |
| macOS Apple Silicon，希望通过应用界面操作 | **Desktop Preview**；未签名社区预览版 |
| macOS，习惯终端，或需要 Gateway 管理员命令 | **Lite** |
| Windows x64 | **Lite**；当前只支持 HTTP 代理主机 |
| Linux | 不需要安装主机版；Linux 可作为客户端接入 |

### Desktop（macOS Apple Silicon）

1. 打开 [Desktop 当前版本](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3)，下载 `proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz`。
2. 解压后把 `ProxyBot.app` 放到“应用程序”。
3. 打开应用。当前 Preview 未签名；如果 macOS 因下载隔离阻止启动，只在确认文件来自上述 Release 后，对这一个应用执行：

   ~~~bash
   xattr -dr com.apple.quarantine /Applications/ProxyBot.app
   open /Applications/ProxyBot.app
   ~~~

   不要关闭整个系统的 Gatekeeper。

### Lite（macOS）

从 [Lite 当前版本](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1) 下载与芯片匹配的文件：Apple Silicon 使用 `proxybot-min-aarch64-apple-darwin.tar.gz`，Intel 使用 `proxybot-min-x86_64-apple-darwin.tar.gz`。然后执行：

~~~bash
cd ~/Downloads
tar -xzf proxybot-min-aarch64-apple-darwin.tar.gz
./proxybot --version
~~~

Intel 主机请把文件名换成 x86_64 版本。此时只完成安装，启动命令在所选模式的步骤中。

### Lite（Windows x64）

从 [Lite 当前版本](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1) 下载 `proxybot-min-x86_64-pc-windows-msvc.zip`，在 PowerShell 中执行：

~~~powershell
$zip = 'proxybot-min-x86_64-pc-windows-msvc.zip'
Expand-Archive $zip -DestinationPath "$env:LOCALAPPDATA\Programs\ProxyBot" -Force
~~~

Windows 防火墙询问时，只允许**专用网络**。

## 3. HTTP 代理模式：推荐主流程

HTTP 代理只改变客户端的代理设置。它最容易开始、最容易恢复，也是当前受支持的核心模式。

### 3.1 启动主机

让主机和客户端连接同一个 Wi-Fi 或局域网。

- **Desktop：** 打开左栏 **Traffic**。本地代理未运行时点击启动。
- **Lite，macOS：** 在解压目录执行 `./proxybot start`，保持终端窗口运行。
- **Lite，Windows：** 在 PowerShell 执行：

  ~~~powershell
  & "$env:LOCALAPPDATA\Programs\ProxyBot\proxybot.exe" start
  ~~~

记下应用或终端显示的 **主机 IP**，例如 `192.168.1.20`。HTTP 代理端口通常是 `8088`，公开 CA 页面是 `http://<主机 IP>:8090/`。不要把 VPN、TUN 或 `198.18.x.x` 地址填给客户端。

### 3.2 在客户端安装并信任公开 CA

只检查普通 HTTP 时可以跳过。要查看 HTTPS 明文，每个客户端只需做一次：

1. 让客户端与主机处于同一网络。
2. 在主机 **Setup** 页用客户端扫描公开 CA 二维码；电脑可以直接打开 `http://<主机 IP>:8090/`。
3. 下载公开证书 `proxybot-ca.crt`。**不要复制、分享或安装 `ca.key` 或任何私钥。**
4. 按下表安装并信任：

| 客户端 | 安装并信任公开 CA |
| --- | --- |
| **Android** | 打开下载的证书 → 按提示安装为 **CA 证书**。MIUI：设置 → 安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书。部分系统和浏览器只信任系统 CA；MIUI 自带浏览器可能仍拒绝用户 CA。 |
| **iPhone / iPad** | 用 Safari 打开 CA 页面并允许下载 → 设置 → 通用 → VPN 与设备管理 → 安装描述文件 → 设置 → 通用 → 关于本机 → 证书信任设置 → 为 **ProxyBot Local CA** 开启完全信任。 |
| **Windows** | 打开 `proxybot-ca.crt` → 安装证书 → 当前用户 → 把证书放入 **受信任的根证书颁发机构**。 |
| **macOS 客户端** | 打开 `proxybot-ca.crt` 加入登录钥匙串 → 打开该证书 → 信任 → **始终信任**。 |
| **Linux** | Debian/Ubuntu：`sudo cp proxybot-ca.crt /usr/local/share/ca-certificates/proxybot.crt && sudo update-ca-certificates`；Fedora：`sudo trust anchor --store proxybot-ca.crt`。Firefox/Chrome 使用独立证书库时还需导入浏览器。 |

证书固定、只信任系统 CA 或主动拒绝用户 CA 的应用，即使完成上述步骤也可能拒绝 HTTPS 检查。不要为了抓包关闭 TLS 安全检查。

### 3.3 在客户端设置 HTTP 代理

**只改代理。IP、子网掩码、路由器和 DNS 全部保持自动。** 主机统一填写 `<主机 IP>`，端口通常是 `8088`。

| 客户端 | 在哪里设置 | 填写内容 |
| --- | --- | --- |
| **Android** | 当前 Wi-Fi → 修改网络 → 高级 → 代理 → 手动 | 主机名 `<主机 IP>`，端口 `8088`；保存后保持 IP 设置为 DHCP。 |
| **iPhone / iPad** | 设置 → Wi-Fi → 当前网络 ⓘ → 配置代理 → 手动 | 服务器 `<主机 IP>`，端口 `8088`；配置 IP 保持自动。 |
| **Windows** | 设置 → 网络和 Internet → 代理 → 手动设置代理 | 地址 `<主机 IP>`，端口 `8088`，打开“使用代理服务器”；网卡 IP 和 DNS 保持自动。 |
| **macOS 客户端** | 系统设置 → 网络 → Wi-Fi → 详细信息 → 代理 | 同时打开网页代理和安全网页代理；服务器 `<主机 IP>`，端口 `8088`。TCP/IP 保持自动。 |
| **Linux** | GNOME/KDE 当前网络连接的代理设置 | HTTP 和 HTTPS 代理填 `<主机 IP>:8088`；IP 与 DNS 保持自动。 |

Android 和 iPhone 请关闭该 Wi-Fi 上的 VPN。Windows 的系统代理可能影响其他网络；测试结束后一定要关闭。

### 3.4 验证

1. 在客户端打开 `https://example.com`。
2. 在 Desktop 的 **Traffic** 或 Lite 浏览器控制页查找 `example.com`。
3. 能看到对应请求才算代理链路成功。只有一条 TLS 连接记录，不等于已经看到 HTTPS 明文；要查看解密后的头与正文，回到第 3.2 节检查 CA 信任和应用限制。

### 3.5 停止并恢复

按这个顺序恢复最稳妥：

1. 客户端把 HTTP 代理改回“关闭”或“无”。
2. 在 Desktop 或 Lite 中停止 HTTP 代理；Lite 随后可以关闭终端窗口。
3. 以后不再检查 HTTPS 时，从客户端删除 `ProxyBot Local CA` 和已下载的 `proxybot-ca.crt`。

## 4. Gateway 模式：只在 HTTP 代理看不到目标应用时使用

Gateway 把主机变成客户端的 IPv4 默认网关。它适合不读取代理设置但会遵循默认网关的应用，以及没有代理选项的测试设备。

!!! warning "先确认你能满足这些前提"
    普通 Wi-Fi Gateway 当前只支持 **macOS 主机 Beta**，需要管理员权限、TUN/pf，以及操作者预先安装且未修改的外部 GPL-3.0 `sing-box`。ProxyBot 不捆绑该程序，Desktop 也不会自行提权。如果你不知道 `sing-box` 是什么，先继续用 HTTP 代理，或请获授权的操作者准备主机。

普通客户端不需要安装 ProxyBot、不需要 root/ADB，也不需要安装 VPN。**WireGuard 是 Gateway 内的实验性高级接入，不是这条新手流程的一部分。**

### 4.1 在主机上检查并启动 Gateway

先准备可信来源的 `sing-box`，然后由主机操作者运行兼容性检查：

~~~bash
proxybot gateway doctor
proxybot gateway status
~~~

只有检查结果明确就绪时才能继续。`BLOCKED`、`WARN`、`UNKNOWN` 或缺少组件都不算就绪，此时回到第 3 节使用 HTTP 代理。

操作者启动普通 Wi-Fi Gateway：

~~~bash
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
~~~

Desktop 的 **Gateway** 页会显示同一套只读兼容性结果和状态。由于 Desktop 不自提权，需要管理员权限的启动操作应按页面给出的命令，使用随应用提供的命令行组件执行。

确认 Gateway 正在运行后，记下主机局域网 IP 和原路由器的 DNS 地址。

### 4.2 在客户端安装并信任公开 CA

方法与第 3.2 节相同：打开 `http://<主机 IP>:8090/`，下载 `proxybot-ca.crt`，在客户端系统里安装并信任。仍然只能安装公开证书，绝不能复制 `ca.key`。

### 4.3 把客户端 IPv4 网关改为主机

**客户端要先关闭 HTTP 代理和 VPN。** 然后选择一个与主机同网段、未被其他设备占用的 IPv4 地址；把路由器/默认网关填为 `<主机 IP>`，DNS 继续使用原路由器通过 DHCP 下发的值。

示例：原路由器是 `192.168.1.1`，主机是 `192.168.1.20`，客户端可临时使用 `192.168.1.50`；子网掩码保持原来的值。不要选择主机或路由器已经在用的地址。

| 客户端 | Gateway 设置步骤 |
| --- | --- |
| **Android** | 设置 → Wi-Fi → 当前网络 → 修改 → IP 设置 **静态** → IP `<未占用同网段地址>`，网关/路由器 `<主机 IP>`，DNS `<原路由器 DNS>`；代理关闭，VPN 关闭。保存后如提示重新连接，按提示继续。 |
| **iPhone / iPad** | 设置 → Wi-Fi → 当前网络 ⓘ → 配置 IP → **手动** → IP `<未占用地址>`，子网掩码 `<原掩码>`，路由器 `<主机 IP>`，DNS `<原路由器 DNS>`；配置代理关闭，VPN 关闭。 |
| **Windows** | 当前 Wi-Fi 的 IPv4 属性 → **使用下面的 IP 地址** → IP `<未占用地址>`，子网掩码 `<原掩码>`，默认网关 `<主机 IP>` → DNS 填 `<原路由器 DNS>`；关闭 Windows 手动代理和 VPN。 |
| **macOS 客户端** | Wi-Fi 详细信息 → TCP/IP → 配置 IPv4 **手动** → IP `<未占用地址>`，子网掩码 `<原掩码>`，路由器 `<主机 IP>`；DNS 填 `<原路由器 DNS>`。在“代理”中关闭网页代理和安全网页代理，关闭普通 VPN。 |
| **Linux** | GNOME 的当前 Wi-Fi 连接设置 → IPv4 → **手动** → 地址 `<未占用地址>`、掩码/前缀 `<原值>`、网关 `<主机 IP>`、DNS `<原路由器 DNS>`。KDE 在 Network → 当前 Wi-Fi → IPv4 → Manual。关闭系统代理和 VPN。部分桌面不提供逐 Wi-Fi 的默认网关界面，需要使用发行版的 NetworkManager 连接编辑器。 |

### 4.4 验证实际覆盖范围

1. 在客户端打开 `https://example.com`，在 Traffic 或 Lite 浏览器控制页查找该请求。
2. Gateway 当前只检查经主机转发的 **IPv4 TCP 80/443 HTTP/HTTPS**。UDP、QUIC、DNS 和其他端口只会转发，不解密，也不保证出现在记录里。
3. 有 TLS 记录不代表 HTTPS 明文已经可见。仍需客户端信任公开 CA，应用也不能固定证书或拒绝用户 CA。
4. 主机 Wi-Fi 或 IP 改变后，Gateway 不会自动重配客户端网络。停止或重启后要重新确认状态，必要时重做本节设置。

### 4.5 停止并恢复

先恢复客户端，再停止主机：

1. 客户端把 IPv4 改回 **DHCP/自动**，确认代理和 VPN 都关闭。
2. 确认客户端可以正常访问网络。
3. 在 macOS 主机停止 Gateway：

   ~~~bash
   sudo proxybot gateway stop
   proxybot gateway status
   ~~~

4. 以后不再检查 HTTPS 时，从客户端删除 ProxyBot CA。

如果停止主机后客户端无法联网，先把客户端 IPv4 恢复为 DHCP/自动，再检查是否还残留手动代理或 VPN。

## 5. 常见问题

| 现象 | 先检查什么 | 怎么恢复 |
| --- | --- | --- |
| HTTP 代理没有出现任何请求 | 主机和客户端是否在同一网络；客户端填的是否为电脑局域网 IP；主机防火墙是否允许 `8088`/`8090`；应用是否真的读取代理 | 修正代理地址或防火墙后重试；若应用始终不读取代理，再评估 Gateway |
| 页面提示证书不受信任 | 客户端是否安装了公开 CA 并完成“信任”而不仅是下载；应用是否只信任系统 CA 或固定证书 | 回到第 3.2 节；不要关闭 TLS 安全检查。证书固定应用只能直通或换用支持用户 CA 的测试版本 |
| Gateway 页面显示未就绪 | macOS 管理员/TUN/pf、外部 `sing-box`、现有 Gateway 或 profile 占用是否满足 | 回到 HTTP 代理，或由操作者按 Gateway 详细文档排查；`WARN`/`UNKNOWN` 都不是就绪 |
| 客户端突然无法联网 | HTTP 模式检查代理是否被关闭或主机已停止；Gateway 模式检查主机 Gateway 是否停止、客户端是否仍用主机作网关 | HTTP 模式关闭代理；Gateway 模式先恢复 DHCP/自动，再停止主机 Gateway |
| 小米/MIUI 关闭代理后仍无法联网 | 旧代理设置可能被缓存 | 确认代理已关闭并重启手机一次 |

## 6. 需要继续深入时

- Gateway 的兼容性矩阵、流量覆盖、恢复边界和管理员操作：[Gateway Beta 详细说明](../gateway-beta.md)和[迁移与回滚矩阵](../gateway-compatibility-migration.md)。
- WireGuard 是 Gateway 内的高级实验接入，需要客户端安装 WireGuard 并启用 VPN，不属于本手册的普通流程。
- Desktop 与 Lite 共用 profile、CA、历史与规则的方式：[共享 profile 说明](../profile-sharing.md)。
- 精确支持证据与已知限制：[路线图](roadmap.md)和[状态说明](../status.md)。

请只在拥有或获准测试的设备、应用和网络上使用 ProxyBot。抓包内容、`ca.key`、访问令牌和高级接入配置都属于敏感信息，不应公开分享。
