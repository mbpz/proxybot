# ProxyBot 用户手册

这是面向普通用户的精简手册。先选 **Desktop 或 Lite**，再选 **HTTP 代理或 Gateway**。
被测试的手机或电脑不需要安装 ProxyBot、VPN 客户端或额外 Agent。

客户端侧只需要**下载并信任公开 CA**以及**修改系统自带的网络/代理设置**。Windows 的
代理入口可能位于“网络和 Internet → 代理”，Linux 的证书信任可能使用系统或浏览器证书库；
这些仍是操作系统自带步骤，不需要再安装额外软件。

## 1. 任选一个版本

Desktop 和 Lite 是两个独立的版本。任选其一即可完成下面两种普通模式；使用其中一个
不需要另外安装另一个。

| 版本 | 适合谁 | 当前已发布的宿主平台 |
| --- | --- | --- |
| **Lite** | 喜欢小型 CLI + 浏览器 UI | macOS arm64/x64、Windows x64 |
| **Desktop** | 喜欢原生 macOS 应用 | macOS arm64 未签名 Preview |

Desktop 自带引擎和内置的 Gateway 控制 sidecar，不需要为 Desktop 再安装一份 Lite。
Lite 是独立二进制，也不依赖 Desktop。在 macOS 上，任选一个版本都能使用本手册中的
两种普通模式。当前 Desktop 是未签名 Preview，不是签名稳定版；当前没有 Linux 宿主包，
下文 Linux 指接入 Lite/Desktop 主机的**客户端设备**。

如果同时安装两者，它们可以共用默认 profile；独占 profile 锁会阻止同时写入，因此切换前
关闭另一个即可。这只是同时安装时的便利行为，不表示两个版本互相依赖。

## 2. 启动主机并确认两个值

1. 让主机和客户端连接到同一个 Wi-Fi/局域网。
2. 启动任选版本：
   - Lite HTTP 代理：运行 `proxybot start`。
   - Desktop HTTP 代理：打开 **Traffic**，若本地代理尚未运行则启动它。
   - Gateway：在 Lite 中执行 `gateway start`，或在 Desktop 的 **Gateway** 页面启动。
     普通 Wi-Fi-only Gateway 当前要求 **macOS 主机**、管理员权限/TUN/pf，以及操作者
     自行安装且未修改的 GPL-3.0 `sing-box`（启用 `with_gvisor`）。ProxyBot 不捆绑该
     程序，也不会静默提权。
3. 从应用画面读取：
   - **主机 IP**，例如 `192.168.1.20`。
   - **HTTP 代理端口**，通常为 `8088`。

公开 CA 页面地址为 `http://<主机 IP>:8090/`。只下载/分发公开的 `ca.crt`；不要复制、
分享或安装 `ca.key`。

## 3. 下载并信任公开 CA（两种模式共用）

普通 HTTP 可以不做证书步骤；要检查 HTTPS 明文，客户端必须信任 ProxyBot CA，并且该
应用不能固定证书或拒绝用户 CA。

| 客户端 | 核心步骤 |
| --- | --- |
| **Android** | 浏览器打开 `http://<主机 IP>:8090/` → **下载 CA 证书** → 设置 → 安全 → 加密与凭据 → 安装证书 → CA 证书 → 选择下载的 `proxybot-ca.crt`。MIUI 常在：设置 → 安全 → 更多安全设置 → 加密与凭据。 |
| **iOS** | Safari 打开 CA 页面 → 允许下载 → 设置 → 通用 → VPN 与设备管理 → 安装描述文件 → 设置 → 通用 → 关于本机 → 证书信任设置 → 对 **ProxyBot Local CA** 开启完全信任。 |
| **Windows** | 打开 CA 页面 → 下载 `proxybot-ca.crt` → 双击打开 → 安装证书 → 当前用户（或本地计算机）→ **受信任的根证书颁发机构** → 完成。 |
| **macOS 客户端** | 打开 CA 页面 → 下载 `proxybot-ca.crt` → 在“钥匙串访问”中打开 → 加入“系统”或登录钥匙串 → 打开该证书 → 信任 → **始终信任**。 |
| **Linux** | 打开 CA 页面 → 下载 `proxybot-ca.crt` → 使用发行版/桌面证书管理器导入。Debian/Ubuntu 可执行：`sudo cp proxybot-ca.crt /usr/local/share/ca-certificates/proxybot.crt && sudo update-ca-certificates`；Fedora 可执行：`sudo trust anchor --store proxybot-ca.crt`。Firefox/Chrome 可能还需要把证书导入浏览器自己的信任库。 |

Linux 没有一个覆盖所有发行版的内置 Wi-Fi/证书界面，因此可能需要证书命令或浏览器证书库
导入；不能宣称所有 Linux 发行版都只靠同一个 Wi-Fi 设置页完成。

## 4. 模式一：HTTP 代理

这是最简单的模式。客户端保持 DHCP/自动 IP、网关和 DNS 不变，只把代理设为
`<主机 IP>:8088`；HTTPS 检查再完成上面的 CA 信任。

| 客户端 | 设置位置 | 核心步骤 |
| --- | --- | --- |
| **Android** | 当前 Wi-Fi 详情 | Wi-Fi → 当前网络 → 编辑/修改网络 → 高级/代理 → 手动 → 主机名 `<主机 IP>`、端口 `8088` → 保存。IP 设置保持 DHCP。 |
| **iOS** | 当前 Wi-Fi 详情 | 设置 → Wi-Fi → 网络右侧 ⓘ → 配置代理 → 手动 → 服务器 `<主机 IP>`、端口 `8088` → 存储。配置 IP 保持自动。 |
| **Windows** | 网络与 Internet 设置 | 设置 → 网络和 Internet → 代理 → 手动设置代理 → 打开 → 地址 `<主机 IP>`、端口 `8088` → 保存。Wi-Fi 网卡保持自动获取 IP/DNS。Windows 此处是用户/系统代理设置，不一定只作用于单个 Wi-Fi。 |
| **macOS 客户端** | 网络/Wi-Fi 详情 | 系统设置 → 网络/Wi-Fi → 详细信息 → 代理 → 打开 **网页代理（HTTP）** 与 **安全网页代理（HTTPS）** → 服务器 `<主机 IP>`、端口 `8088` → 好。TCP/IP 保持自动。 |
| **Linux** | 桌面网络设置 | GNOME：设置 → 网络/Wi-Fi → 当前连接设置 → 代理 → 手动 → HTTP/HTTPS 代理 `<主机 IP>:8088`。KDE：系统设置 → 网络 → Wi-Fi 连接 → 代理 → 手动。有些桌面把它实现为全局代理而非单个 Wi-Fi 配置；IP/DNS 保持自动。 |

## 5. 模式二：Wi-Fi-only 透明 Gateway

此模式让客户端把普通流量交给主机，不需要逐应用代理。先确认主机 **Gateway →
WiFi-only/SingBox** 已运行且健康；再在客户端关闭 HTTP 代理，把主机 Mac 设为 IPv4
网关。客户端不需要安装 ProxyBot App 或 VPN 客户端。

在客户端所在网段选择一个未占用地址，例如路由器 `192.168.1.1`、主机 `192.168.1.20`
时可选 `192.168.1.50`。DNS 填原路由器下发的值。完成后，该 Wi-Fi 的 IPv4 流量会经
主机 Gateway。

| 客户端 | Wi-Fi/网络核心步骤 |
| --- | --- |
| **Android** | 设置 → Wi-Fi → 当前网络 → 编辑/修改 → IP 设置 → **静态** → IP `<同网段未占用地址>`、网关/路由器 `<主机 IP>`、DNS `<路由器 DNS>` → 代理 **无/关闭** → 保存，VPN 关闭。 |
| **iOS** | 设置 → Wi-Fi → 网络右侧 ⓘ → 配置 IP → **手动** → IP 地址 `<同网段未占用地址>`、子网掩码 `<同网段掩码>`、路由器 `<主机 IP>`、DNS `<路由器 DNS>` → 配置代理 → **关闭** → 存储，VPN 关闭。 |
| **Windows** | 设置 → 网络和 Internet → Wi-Fi → 硬件属性/适配器属性 → Internet 协议版本 4 (TCP/IPv4) → 属性 → **使用下面的 IP 地址**：IP `<未占用地址>`、子网掩码 `<同网段掩码>`、默认网关 `<主机 IP>` → **使用下面的 DNS 服务器地址** `<路由器 DNS>` → 确定。Windows 手动代理设为关闭。 |
| **macOS 客户端** | 系统设置 → 网络/Wi-Fi → 详细信息 → TCP/IP → 配置 IPv4 → **手动** → IP 地址 `<未占用地址>`、子网掩码 `<同网段掩码>`、路由器 `<主机 IP>` → DNS `<路由器 DNS>` → 好。在“代理”中关闭 HTTP/HTTPS 代理。 |
| **Linux** | GNOME：设置 → Wi-Fi → 当前连接设置 → IPv4 → **手动** → 地址 `<未占用地址>`、子网掩码/前缀 `<同网段>`、网关 `<主机 IP>` → DNS `<路由器 DNS>` → 应用。KDE：网络 → Wi-Fi 连接 → IPv4 → 手动 → 添加地址/网关/DNS。将桌面代理设为关闭/系统禁用。个别发行版的图形界面可能不提供逐 Wi-Fi 网关栏，需要使用该发行版的 NetworkManager 连接编辑器。 |

## 6. 验证与恢复

1. 客户端打开 `https://example.com`。CA 已信任且应用不固定证书时，请求应出现在 Lite
   浏览器 UI 或 Desktop 的 Traffic 页面。只有 TLS 行不代表已经解密 HTTPS 明文。
2. 普通 HTTP 按显式代理或 Gateway 转发；UDP、QUIC、DNS 不解密；固定证书或不信任
   用户 CA 的应用可能拒绝 HTTPS 检查。
3. 测试后立即恢复客户端：
   - HTTP 代理：把代理改回关闭/无；IP/DNS 原本没有改。
   - Gateway：把 IPv4 改回 DHCP/自动，确认路由器/DNS 自动、代理/VPN 均关闭。
4. 不再测试时，从客户端移除 **ProxyBot Local CA**，并删除下载的 `proxybot-ca.crt`。
   MIUI 若关闭代理后仍缓存旧代理，正常重启一次。
5. 停止主机代理或 Gateway；Gateway 停止后会恢复主机 TUN/PF/路由。

## 7. 常见问题

- **没有请求：** 确认客户端和主机在同一局域网、应用显示的主机 IP 正确、主机防火墙允许
  `8088`/`8090`（HTTP 代理），或允许转发流量（Gateway）。
- **出现证书警告：** 该客户端没有信任 CA，或应用固定/忽略用户 CA。不要关闭安全检查，
  不要绕过警告。
- **找不到 Gateway 设置：** 当前普通 Gateway 需要 macOS 主机、root/TUN/pf 和外部
  `sing-box`；不支持该能力的宿主平台应使用 HTTP 代理模式。
- **设备无法上网：** Gateway 模式下恢复 DHCP/自动并停止 Gateway；HTTP 模式下关闭客户端
  手动代理。

高级 WireGuard VPN 是需要设备安装 WireGuard 客户端/VPN 的开发者 opt-in，不属于这份
普通用户两种模式手册。
