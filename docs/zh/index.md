![ProxyBot logo](../assets/brand/ProxyBot.svg)

# ProxyBot

**通过一台主机电脑，查看手机和其他电脑发出的 HTTP/HTTPS 请求。** 客户端不安装 ProxyBot，只需要信任公开证书并使用系统自带的网络设置。

[打开使用手册](manual.md){ .md-button .md-button--primary }
[比较两种模式](#modes){ .md-button }

!!! tip "先这样选"
    第一次使用先选 **HTTP 代理模式**。只有目标应用不读取 HTTP 代理、在记录里完全看不到时，才改用 **Gateway 模式**。Gateway 是 macOS Beta 回退方案，不是覆盖更全的升级版。

<a id="modes"></a>

## 两种模式

模式决定客户端怎样把流量交给 ProxyBot。

| | **HTTP 代理模式** | **Gateway 模式** |
| --- | --- | --- |
| 它做什么 | 让浏览器或遵循代理设置的应用，把请求交给主机上的 ProxyBot | 把主机设为客户端默认网关，让普通 IPv4 流量经过主机 |
| 客户端改什么 | 填 HTTP 代理；IP、网关和 DNS 保持自动 | 手动设置 IPv4 网关；关闭 HTTP 代理 |
| 什么时候用 | 调试网站、接口、移动应用或 WebSocket；应用会读取代理设置 | 目标应用在 HTTP 代理中完全看不到、设备没有代理选项，或多款应用需要遵循同一条网关路由 |
| 主机要求 | macOS 或 Windows 上的 Lite，或 macOS 上的 Desktop | 当前仅 macOS 主机，Beta：管理员权限、TUN/pf 和外部 `sing-box` |
| 当前定位 | **推荐的核心模式** | **回退用 Beta** |

Gateway 当前只检查经主机转发的 IPv4 TCP 80/443 HTTP/HTTPS；UDP、QUIC、DNS 和其他流量只转发、不检查。无论使用哪种模式，要查看 HTTPS 明文，客户端都必须信任 ProxyBot 公开 CA，应用也必须接受用户证书且没有固定证书。

## 两种产品形态

产品形态决定你在主机上怎样启动和操作 ProxyBot。任选一种，Lite 与 Desktop 互不依赖。

| 形态 | 适合谁 | 当前主机平台 |
| --- | --- | --- |
| **ProxyBot Lite** | 小型命令行 + 浏览器界面；习惯终端操作 | macOS arm64/x64 和 Windows x64，CLI 2.3.1 |
| **ProxyBot Desktop** | 原生应用，直接使用 Traffic、Devices、Gateway 和 Setup 页面 | macOS arm64，Desktop 0.0.2 Preview 3，未签名 Preview |

两种形态共用 CA、历史、规则和 profile，但同一时刻只能由一端使用。Desktop 已包含引擎和 Gateway 控制组件，不需要再装 Lite。

## 它能帮你做什么

- **定位请求失败：** 在 Traffic 中查看方法、URL、状态码、耗时，以及解密后的请求与响应。
- **检查 HTTPS 或 WebSocket：** 在 CA 信任和应用证书策略允许时，查看头、正文和 WebSocket 帧。
- **保留现场：** 回看抓包历史，导出 HAR，或把已捕获请求复制为 cURL。
- **聚焦目标应用：** 用规则归类流量，把证书固定的应用放入直通列表。

## 第一次测试

1. **安装一种主机形态。** 让主机和客户端连接同一个 Wi-Fi/局域网。
2. **启动主机。** 记下局域网 IP 和 HTTP 代理端口，通常为 `8088`。
3. **客户端信任公开 CA。** 打开 `http://<主机 IP>:8090/`，只安装 `proxybot-ca.crt`；普通 HTTP 测试可以跳过。
4. **先设 HTTP 代理。** 客户端代理填 `<主机 IP>:8088`，IP、网关和 DNS 保持自动；只有仍看不到目标应用时才按手册使用 Gateway。
5. **验证并恢复。** 打开 `https://example.com`，请求必须出现在 Traffic 或 Lite 浏览器控制页；随后关闭代理或恢复 DHCP，并停止主机服务。

[使用手册](manual.md)分别给出 Android、iPhone/iPad、Windows、macOS 和 Linux 在两种模式下的完整步骤。

## 当前边界

HTTP 代理是受支持的核心模式。Gateway 是 macOS Beta，依赖管理员/TUN/pf 权限和操作者自行安装的 GPL-3.0 `sing-box`；ProxyBot 不捆绑它。WireGuard 是 Gateway 内的实验性高级接入方式，不属于普通用户流程。

已发布产物是未签名开源社区构建。Desktop 是 Preview，macOS 包未做 Developer ID 签名或公证。Linux 在这里是客户端平台，当前版本没有 Linux 主机安装包。

请仅在拥有或获准测试的设备、应用和网络上使用 ProxyBot。证据与详细限制见[路线图](roadmap.md)、[状态说明](../status.md)和[发布检查清单](../release-checklist.md)。
