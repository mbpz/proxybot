<p align="center">
  <img src="brand/ProxyBot.svg" width="104" height="104" alt="ProxyBot logo">
</p>

# ProxyBot

[English](README.md) | **简体中文**

**在一台电脑上，查看手机、平板和其他电脑发出的 HTTP/HTTPS 请求。** 被检查的设备只需要下载公开证书并修改系统网络设置，不需要安装 ProxyBot。

[开始使用](docs/zh/manual.md) · [两种模式](#两种模式) · [产品形态](#两种产品形态) · [路线图](docs/zh/roadmap.md) · [最新版本](https://github.com/mbpz/proxybot/releases)

> ProxyBot 适合测试自己拥有或获准测试的应用、设备和网络。抓包内容、证书私钥和访问令牌都属于敏感信息。

## 两种模式

模式决定客户端怎样把流量交给 ProxyBot。**第一次使用先选 HTTP 代理模式；只有 HTTP 代理收不到目标应用的请求时，才改用 Gateway 模式。**

| | **HTTP 代理模式** | **Gateway 模式** |
| --- | --- | --- |
| 它解决什么问题 | 让浏览器或遵循代理设置的应用，把请求交给主机上的 ProxyBot | 让不会读取代理设置的应用，也把普通 IPv4 流量交给主机 |
| 客户端改哪里 | 只填 HTTP 代理地址，IP、网关和 DNS 保持自动 | 把 IPv4 默认网关改为主机；代理关闭 |
| 典型场景 | 调试网站、接口、移动应用或 WebSocket；验证手机和电脑发出的请求 | HTTP 代理中看不到目标应用；设备没有代理选项；需要观察一台测试设备上多个遵循网关路由的应用 |
| 主要前提 | 主机和客户端在同一 Wi-Fi/局域网；应用遵循代理 | 当前仅 macOS 主机可用，属于 Beta；需要管理员权限、外部 `sing-box` 和可修改默认网关的客户端 |
| 当前定位 | **推荐方式，受支持的核心模式** | **回退方式，macOS Beta** |

Gateway 不是 HTTP 代理的升级版，也不会自动看到设备上的所有内容。它当前只检查经主机转发的 IPv4 TCP 80/443 HTTP/HTTPS；UDP、QUIC、DNS 等流量只转发、不解密。证书固定或不信任用户证书的应用仍可能拒绝 HTTPS 检查。

### 它帮你完成什么

- **定位请求问题：** 在 Traffic 中查看请求方法、地址、状态码、耗时，以及解密后的请求和响应。
- **检查 HTTPS 和 WebSocket：** 客户端信任 ProxyBot 公开 CA 且应用允许后，查看 HTTP/HTTPS 头与正文和 WebSocket 帧。
- **保留和分享现场：** 用 SQLite 历史回看请求，导出 HAR，或复制已捕获请求为 cURL。
- **减少无关噪声：** 用规则按域名归类应用，把证书固定的应用放入直通列表。

## 两种产品形态

形态决定你在主机上怎样启动和操作 ProxyBot。**任选一种即可；Lite 和 Desktop 不需要同时安装。**

| 产品形态 | 适合谁 | 当前发布与主机平台 |
| --- | --- | --- |
| **ProxyBot Lite**（命令行 + 浏览器界面） | 习惯终端，或使用 Windows；需要小型、独立的主机程序 | [CLI 2.3.1](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1)；macOS arm64/x64、Windows x64 |
| **ProxyBot Desktop**（原生桌面应用） | 希望直接在 macOS 应用中操作 Traffic、Devices、Gateway 和 Setup | [Desktop 0.0.2 Preview 3](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3)；macOS arm64，未签名 Preview |

在 macOS 上，任一种形态都能完成普通 HTTP 代理流程；Gateway Beta 仍受上文主机和依赖条件限制。Desktop 已包含引擎和 Gateway 控制组件，不需要另装 Lite 来补全。两者共用同一份 CA、历史、规则和 profile，但同一时刻只能由一端使用。

## 新手最短路径

1. **在一台电脑上安装一种产品形态。** 把它当作主机，并让手机或其他电脑与它连接同一个 Wi-Fi/局域网。
2. **启动主机并记下主机 IP。** HTTP 代理通常使用端口 `8088`，公开 CA 页面使用 `http://<主机 IP>:8090/`。
3. **客户端信任公开 CA。** 只安装下载的 `proxybot-ca.crt`；不要复制或分享 `ca.key`。只检查普通 HTTP 时可以跳过。
4. **选择一种模式。** 先在客户端设置 HTTP 代理；确实收不到目标应用请求时，再按手册使用 Gateway。
5. **打开 `https://example.com` 验证。** 请求出现在 Traffic 或浏览器控制页才算成功；结束后恢复客户端设置并停止主机服务。

完整的安装命令、Android、iPhone/iPad、Windows、macOS 和 Linux 设置步骤，以及停止与恢复方法都在 **[ProxyBot 使用手册](docs/zh/manual.md)**。手册先说明两种模式，再按模式展开步骤。

## 当前状态与边界

- **HTTP 代理模式是核心支持路径。** Lite 可在 macOS arm64/x64 和 Windows x64 运行；Desktop 当前是 macOS arm64 Preview。Windows x64 已有构建与发布验证，但尚无物理设备验收声明。
- **Gateway 模式是 macOS Beta。** 普通 Wi-Fi Gateway 需要管理员权限、TUN/pf 和操作者另行安装的 GPL-3.0 `sing-box`；ProxyBot 不捆绑它，Desktop 也不会自行提权。WireGuard 是 Gateway 内的高级实验接入，不是第三种模式，也不属于新手流程。
- **HTTPS 明文可见有条件。** 客户端必须信任 ProxyBot CA，应用不能固定证书或忽略用户 CA。ProxyBot 不会绕过证书校验。
- **发布物是未签名开源社区构建。** Desktop 当前为未签名 Preview；macOS 包未做 Developer ID 签名或公证。Linux 在这里是客户端平台，当前没有 Linux 主机安装包。

完整证据与限制见[路线图](docs/zh/roadmap.md)、[状态说明](docs/status.md)和[发布检查清单](docs/release-checklist.md)。需要验证结果而不是产品概览时，请查这些页面。

## 深入阅读

- [使用手册](docs/zh/manual.md)：普通用户从选择模式到恢复设置的完整流程。
- [路线图](docs/zh/roadmap.md)：现在可用什么、Beta 还差什么、哪些不构成承诺。
- [Gateway Beta 详细说明](docs/gateway-beta.md)：兼容性、网络覆盖、WireGuard 和管理员操作。
- [Lite 说明](minimal/README.md)与 [Desktop 说明](desktop/README.md)：各产品形态的开发与运行细节。
- [产品文档站](https://mbpz.github.io/proxybot/)：English / 中文使用手册与版本资料。

## 开发与验证

本仓库不要求本地制作发布包。日常改动只需运行对应的轻量级测试：

~~~bash
cargo test --locked --manifest-path minimal/Cargo.toml
~~~

发布二进制、压缩包和校验文件只由 `.github/workflows/` 中的 CI 生成。开发规则、源码地图和平台边界见 [CLAUDE.md](CLAUDE.md)。

## 许可证

ProxyBot 使用 [MIT License](LICENSE)。Gateway Beta 使用单独安装、未经修改的 GPL-3.0 `sing-box`，本仓库不捆绑或再分发该程序。详见 [许可说明](docs/legal/sing-box.md)。
