# 快速开始

第一次使用只需要在一台电脑安装 ProxyBot。手机和其他电脑作为客户端，不需要安装
ProxyBot。

完整步骤、安装命令和 Android、iPhone、Windows、macOS、Linux 的客户端设置统一放在
[新手使用指南](manual.md)。

## 先做这个选择

| 你的情况 | 选择 |
| --- | --- |
| macOS Apple Silicon | 优先使用 **Desktop Preview**（当前为 [`desktop-v0.0.2-preview.2`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.2)） |
| macOS 或其他支持 Lite 的平台，愿意使用终端 | 使用 **Lite** |
| 第一次使用 | 先使用 **HTTP 代理** |
| HTTP 代理没有任何记录，App 不读取系统代理 | 再考虑 **Gateway** |

Desktop 和 Lite 是两个独立版本，任选一个即可，不需要同时安装。Windows 当前只支持
Lite HTTP 代理主机；Gateway 主机当前只有 macOS 版本。Linux 当前作为客户端接入。

## 新手主流程

1. 安装并打开 Desktop，或在终端运行 Lite 的 `proxybot start`。
2. 在主机界面记下 **主机 IP**；代理端口通常为 `8088`。
3. 在客户端扫码下载并信任 ProxyBot 公开 CA。只检查普通 HTTP 时可以跳过。
4. 客户端只设置 HTTP 代理：服务器 `<主机 IP>`，端口 `8088`。IP 和 DNS 保持自动。
5. 打开 `https://example.com`，在 Desktop **Traffic** 或 Lite 浏览器界面看到请求即成功。
6. 测试结束后关闭客户端代理，再停止主机 ProxyBot。

## 当前产品边界

- Desktop 当前是未签名 Preview，仍需要手动校验和安装，尚不是签名后的正式消费软件。
- 普通 Gateway 当前是 macOS Beta，需要管理员权限和外部 `sing-box`，还没有成为
  Desktop 内置的开箱即用功能。
- WireGuard 是高级接入路径，不属于新手主流程。
- 被检查设备不需要安装 ProxyBot。HTTP 代理只需设置代理；Gateway 只适用于能够修改
  默认网关的设备。

具体操作见[新手使用指南](manual.md)，Gateway 和高级路径见
[Gateway 文档](../gateway-beta.md)。
