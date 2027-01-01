# ProxyBot 新手使用指南

ProxyBot 只安装在一台**主机电脑**上。手机、平板和其他电脑都作为客户端，不需要安装
ProxyBot。

第一次使用请先走 **HTTP 代理**流程：只需要在客户端填写一个代理地址。应用不读取系统
代理、或者需要观察整台设备时，再使用文末的 Gateway 流程。

## 1. 选择 Desktop 或 Lite

两个版本任选一个，不需要同时安装。

| 你的情况 | 安装哪个 | 能作为 Gateway 主机吗 |
| --- | --- | --- |
| macOS Apple Silicon，希望打开应用就能操作 | **Desktop Preview** | 可以，当前仍有限制 |
| macOS，愿意使用终端 | **Lite** | 可以 |
| Windows x64 | **Lite** | 当前不可以，只支持 HTTP 代理主机 |
| Linux | 不需要安装主机版 | Linux 可以作为客户端接入主机；Gateway 客户端只接入 macOS 主机 |

Desktop 当前是未签名 Preview。正式安装包签名和自动升级尚未完成，这是 Desktop 还不能
作为普通消费软件直接分发的主要缺口。

## 2. 安装并启动主机

### Desktop：macOS Apple Silicon

1. 打开 [Desktop 当前版本](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3)，
   下载 `proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz` 和同名的 `.sha256` 文件。
2. 打开“终端”，执行：

   ```bash
   cd ~/Downloads
   shasum -a 256 -c proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz.sha256
   tar -xzf proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz
   ```

   第一行必须显示 `OK`。不是 `OK` 时删除下载文件并重新下载。

3. 把解压得到的 `ProxyBot.app` 拖进“应用程序”。
4. 直接打开 `ProxyBot.app`。当前 Preview 未签名，如果 macOS 因下载隔离阻止启动，在确认
   校验值正确后，只对这个应用执行：

   ```bash
   xattr -dr com.apple.quarantine /Applications/ProxyBot.app
   open /Applications/ProxyBot.app
   ```

   不要关闭整个系统的 Gatekeeper。

5. 打开左栏 **Traffic**。本地代理没有运行时，点击启动。
6. 记下页面显示的 **主机 IP**（例如 `192.168.1.20`）和端口（通常 `8088`）。

### Lite：macOS 或 Windows

**macOS：**打开“终端”，执行：

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version
proxybot start
```

`proxybot start` 会启动 HTTP 代理并打开浏览器控制页。保持这个终端窗口运行。

**Windows x64：**从 [Lite 当前版本](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1)
下载 `proxybot-min-x86_64-pc-windows-msvc.zip` 和 `.sha256` 文件。打开 PowerShell，进入下载
目录后执行：

```powershell
$zip = 'proxybot-min-x86_64-pc-windows-msvc.zip'
$expected = (Get-Content "$zip.sha256").Split(' ')[0]
$actual = (Get-FileHash -Algorithm SHA256 $zip).Hash
if ($expected -ne $actual) { throw 'ProxyBot checksum mismatch' }
Expand-Archive $zip -DestinationPath "$env:LOCALAPPDATA\Programs\ProxyBot" -Force
& "$env:LOCALAPPDATA\Programs\ProxyBot\proxybot.exe" start
```

Windows 防火墙询问时，只允许**专用网络**。保持 PowerShell 窗口运行。

主机和客户端必须连接同一个 Wi-Fi 或局域网。记下主机画面显示的 **主机 IP**；HTTP 代理
端口通常是 `8088`，CA 页面是 `http://<主机 IP>:8090/`。不要把 VPN、TUN 或
`198.18.x.x` 地址填给客户端。

## 3. 客户端安装并信任 ProxyBot CA

只检查普通 HTTP 时可以跳过这一步。要查看 HTTPS 明文，每个客户端只需做一次：

1. 让客户端与主机连接同一个网络。
2. 在主机 **Setup** 页面用客户端扫描公开 CA 二维码。电脑无法扫码时，直接打开
   `http://<主机 IP>:8090/`。
3. 下载公开证书 `proxybot-ca.crt`。不要复制或分享 `ca.key` 或任何私钥。
4. 按客户端系统完成安装和信任：

| 客户端 | 安装并信任公开 CA |
| --- | --- |
| **Android** | 打开下载的证书 → 按系统提示安装为 **CA 证书**。MIUI：设置 → 安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书。 |
| **iPhone / iPad** | Safari 打开 CA 页面并允许下载 → 设置 → 通用 → VPN 与设备管理 → 安装描述文件 → 设置 → 通用 → 关于本机 → 证书信任设置 → 为 **ProxyBot Local CA** 开启完全信任。 |
| **Windows** | 双击 `proxybot-ca.crt` → 安装证书 → 当前用户 → 将证书放入 **受信任的根证书颁发机构**。 |
| **macOS 客户端** | 双击 `proxybot-ca.crt` 加入登录钥匙串 → 打开该证书 → 信任 → **始终信任**。 |
| **Linux** | 用发行版证书管理器导入。Debian/Ubuntu：`sudo cp proxybot-ca.crt /usr/local/share/ca-certificates/proxybot.crt && sudo update-ca-certificates`；Fedora：`sudo trust anchor --store proxybot-ca.crt`。浏览器使用独立证书库时还要导入浏览器。 |

不信任 CA 的应用、固定证书的应用和部分系统工具即使完成上述步骤，也可能拒绝 HTTPS
检查。不要为了抓包关闭 TLS 安全检查。

## 4. 客户端设置 HTTP 代理

这是首次使用的默认方式。**只改代理，IP、子网掩码、路由器和 DNS 全部保持自动。**

客户端填写的主机统一是 `<主机 IP>`，端口统一是 `8088`。

| 客户端 | 在哪里设置 | 填写内容 |
| --- | --- | --- |
| **Android** | 当前 Wi-Fi → 修改网络 → 高级 → 代理 → 手动 | 主机名 `<主机 IP>`，端口 `8088` |
| **iPhone / iPad** | 设置 → Wi-Fi → 当前网络 ⓘ → 配置代理 → 手动 | 服务器 `<主机 IP>`，端口 `8088` |
| **Windows** | 设置 → 网络和 Internet → 代理 → 手动设置代理 | 地址 `<主机 IP>`，端口 `8088`，打开“使用代理服务器” |
| **macOS 客户端** | 系统设置 → 网络 → Wi-Fi → 详细信息 → 代理 | 同时打开网页代理和安全网页代理；服务器 `<主机 IP>`，端口 `8088` |
| **Linux** | GNOME/KDE 当前网络连接的代理设置 | HTTP 和 HTTPS 代理都填 `<主机 IP>:8088` |

Android 和 iPhone 关闭该公司 Wi-Fi 上的 VPN。Windows 的系统代理可能影响所有网络，
测试结束后务必关闭。

## 5. 确认成功并停止

1. 在客户端打开 `https://example.com`。
2. 在 Desktop 的 **Traffic** 或 Lite 的浏览器界面中应出现 `example.com` 请求。
3. 看到请求即表示代理链路成功。HTTPS 显示为 TLS 握手失败时，先检查客户端是否真正信任
   CA，以及应用是否固定证书。

测试结束后按原路恢复：

1. 客户端把 HTTP 代理改回“关闭”或“无”。
2. 在 Desktop 或 Lite 中停止 HTTP 代理；Lite 终端窗口可以随后关闭。
3. 以后不再检查 HTTPS 时，从客户端删除 `ProxyBot Local CA`。

HTTP 代理没有出现任何请求时，依次检查：客户端与主机是否在同一网络；填写的是否为电脑的
局域网 IP；主机防火墙是否允许 `8088`。小米/MIUI 关闭代理后仍无法联网时，重启手机一次。

## Gateway：仅在应用不读取代理时使用

如果 HTTP 代理已经能收到请求，不要使用 Gateway。只有以下情况才需要它：

- App 不读取系统 HTTP 代理，代理记录为空。
- 需要观察一台测试设备上多个应用的 IPv4 HTTP/HTTPS 活动。
- 电视、机顶盒或其他设备没有代理设置，但可以把默认网关改为电脑。

**当前限制：**普通 Gateway 只支持 macOS 主机 Preview，需要管理员权限，并要求操作者
另外安装外部 `sing-box`。Desktop 尚未把该组件内置，因此目前不能把 Gateway 作为小白
用户的开箱即用流程。普通客户端只需要改 Wi‑Fi 设置，不需要安装 ProxyBot 或 VPN。

### Gateway 三个核心步骤

1. 在 macOS 主机的 Desktop **Gateway** 页面启动普通 Wi‑Fi Gateway；Lite 使用
   `proxybot gateway` 系列命令。当前必须先运行兼容性检查并准备好外部 `sing-box`。
2. 在客户端关闭 HTTP 代理和 VPN，把 IPv4 设置为手动：IP 填同一网段中未占用的地址，
   路由器/默认网关填 **主机 IP**，DNS 继续填原路由器 DNS。
3. 验证完成后，把客户端 IPv4 改回 DHCP/自动，并停止主机 Gateway。

| 客户端 | Gateway 只改这几项 |
| --- | --- |
| **Android** | Wi-Fi 修改网络 → IP 设置 **静态** → IP `<未占用同网段地址>`，网关 `<主机 IP>`，DNS `<原路由器 DNS>`；代理关闭，VPN 关闭。 |
| **iPhone / iPad** | Wi-Fi ⓘ → 配置 IP → **手动** → IP `<未占用地址>`，子网掩码 `<同网段掩码>`，路由器 `<主机 IP>`，DNS `<原路由器 DNS>`；配置代理关闭，VPN 关闭。 |
| **Windows** | 当前 Wi-Fi 的 IPv4 属性 → **使用下面的 IP 地址** → IP `<未占用地址>`，默认网关 `<主机 IP>`，DNS `<原路由器 DNS>`；关闭手动代理。 |
| **macOS 客户端** | Wi-Fi 详细信息 → TCP/IP → IPv4 **手动** → IP `<未占用地址>`，路由器 `<主机 IP>`，DNS `<原路由器 DNS>`；关闭 HTTP/HTTPS 代理。 |
| **Linux** | 当前连接的 IPv4 改为手动 → 地址 `<未占用同网段地址>`，网关 `<主机 IP>`，DNS `<原路由器 DNS>`；关闭系统代理。 |

Gateway 只保证把发往主机的 IPv4 默认路由流量送入电脑，不代表所有内容都能查看。当前
ProxyBot 只检查 IPv4 TCP 80/443 上的 HTTP/HTTPS；其他端口、UDP、QUIC 和 DNS 默认只
转发、不检查，IPv6 也不能作为完整覆盖承诺。WireGuard 不属于新手主流程，见
[Gateway 详细说明](../gateway-beta.md)。

完整测试、兼容性、WireGuard 和恢复边界见 [Gateway Beta 文档](../gateway-beta.md)
和 [兼容、迁移与回滚矩阵](../gateway-compatibility-migration.md)。
