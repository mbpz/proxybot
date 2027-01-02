![ProxyBot logo](../assets/brand/ProxyBot.svg)

# 产品路线图

这页用用户能理解的语言说明产品方向和当前边界，不是带日期的发布承诺。精确验证证据、已知缺口和平台支持以[状态说明](../status.md)及[发布检查清单](../release-checklist.md)为准。

## 产品结构

ProxyBot 分为 **两种流量模式** 和 **两种产品形态**。

| 层级 | 选择 | 解决的问题 |
| --- | --- | --- |
| 模式 | **HTTP 代理** | 让遵循代理设置的浏览器和应用，把请求交给主机上的 ProxyBot |
| 模式 | **Gateway** | 让不能使用 HTTP 代理的应用或设备，把普通 IPv4 流量交给主机 |
| 形态 | **Lite** | 用小型命令行程序和浏览器界面操作主机 |
| 形态 | **Desktop** | 用原生 macOS 应用操作主机 |

模式回答“客户端流量怎样到达 ProxyBot”，形态回答“我在主机上怎样操作 ProxyBot”。这是两个独立选择；产品形态不会产生第三种流量模式。

## 现在可以用什么

| 用户能力 | 当前状态 | 主要作用 |
| --- | --- | --- |
| **HTTP 代理模式** | **受支持的核心路径** | 不改变客户端 IP、网关或 DNS，检查遵循代理设置的浏览器和应用请求 |
| 实时流量工作台 | 可用 | 找到请求，并在允许 HTTPS 检查时查看方法、URL、状态、耗时、头和正文 |
| HTTPS 检查 | 需要客户端信任 CA | 查看接受公开 CA 且没有固定证书的应用明文 |
| WebSocket 检查 | 在受支持的抓包路径中可用 | 按主机查看已捕获的帧 |
| 历史、HAR 与 cURL | 可用，具体能力依平台而定 | 回看或分享抓到的证据 |
| 规则与直通 | 可用 | 归类流量，让证书固定的应用绕过拦截 |

当前已发布 **ProxyBot Lite 2.3.1**（[`minimal-v2.3.1`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1)）和 **ProxyBot Desktop 0.0.3 Preview 1**（[`desktop-v0.0.3-preview.1`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.3-preview.1)）。Lite 支持 macOS arm64/x64 和 Windows x64；Desktop 是 macOS arm64 的未签名社区 Preview。两者共用产品 profile、CA、历史和规则，同一时刻只允许一端写入。

## Beta 与 Preview 范围

| 领域 | 当前承诺 | 尚未完成的部分 |
| --- | --- | --- |
| **Gateway 模式** | macOS Beta 回退方式；普通 Wi-Fi Gateway 使用 SingBox/TUN/pf 透明路径 | 需要管理员权限和 ProxyBot 不捆绑的 GPL-3.0 `sing-box`。网络变化仍需显式重启。真机 Gateway、交互式休眠/Wi-Fi/CIDR 切换和物理 Mac 覆盖还没有完整验收声明。 |
| **Gateway 覆盖范围** | 检查经主机转发的 IPv4 TCP 80/443 HTTP/HTTPS | UDP、QUIC、DNS、其他端口、证书固定应用和完整 IPv6 检查都不在当前覆盖承诺内 |
| **WireGuard 接入** | Gateway 内的高级/开发者 opt-in，当前为 RC | 客户端需要 WireGuard 应用、配置和 VPN。iPhone、Android、桌面端的物理矩阵证据仍不完整。它不是新手流程，也不是第三种核心模式。 |
| **Desktop** | 带 Lite 2.3.1 sidecar 的未签名 macOS arm64 社区 Preview | 还不是签名稳定消费版；物理 OS 输入/无障碍和特权 Gateway 验收尚未完整。 |

这些边界本身就是产品约定。Preview 或 Beta 的含义是：普通用户应能看清哪些条件已经就绪，缺少条件时回到 HTTP 代理。

## 接下来关注什么

下面按用户价值列出候选方向，均没有承诺的版本或日期。

1. **让两种模式的路径更容易判断和恢复。** 改善 CA 信任、Gateway 就绪状态、网络切换和停止测试时的反馈。Gateway 检查失败或状态未知时，必须继续回到 HTTP 代理。
2. **补做可选的高置信度验证。** 真机 Gateway 与 WireGuard、长时间运行、休眠/唤醒和网络切换，是未来申请 GA 或扩大支持声明时可做的工作。当前社区 Preview 不以这些为发布前提。
3. **根据用户反馈加固 Desktop。** 修复问题和把设置指引做清楚，优先于增加更多顶层入口。Windows 运行/打包、签名分发和物理无障碍验收需要另行明确范围和验证。
4. **以后再探索抓包扩展。** 规则动作、重写、Mock、重放和插件钩子仍是备选想法，不属于当前已支持的两模式工作流。

共享 NAT 或逐设备身份更强的入口适配，只有在出现明确需求时才重新评估，目前没有排期。

## 当前没有承诺

- 没有 Gateway GA 日期，也没有把 Gateway 改成默认模式的日期。
- 不承诺由 ProxyBot 捆绑或再分发 `sing-box`。
- 不承诺解密 UDP、QUIC、DNS、固定证书，或看到一台设备上的全部应用。
- 没有另行批准和验证前，不承诺 Linux 主机包、Windows Desktop 运行版或签名/公证 macOS 构建。
- “接下来关注什么”中的每一项都不保证进入下一个版本。

逐版本验证证据见[状态说明](../status.md)、[当前版本报告](../release-2.3.1-preview3.md)和[发布检查清单](../release-checklist.md)。要开始使用，请看[用户手册](manual.md)。
