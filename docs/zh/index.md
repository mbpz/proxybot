# ProxyBot

轻量级 macOS / Windows MITM 流量调试工具，由一个 Rust CLI 和本地 Web UI 组成。当前已发布版本为 **2.1.1**（GitHub Release `ProxyBot CLI v2.1.1`，tag `minimal-v2.1.1`，2026-12-26T03:49:54Z 发布）；macOS arm64/x64 与 Windows x64 包全部 10 个资产已下载并与 `.sha256` 及 GitHub API digest 核对通过，托管 CI run `51889312128`、Pages run `51889312113`、release run `51890630390` 均成功（arm64 首次排队取消后同一 job 重跑成功）。之前已发布的 2.0.0（`minimal-v2.0.0`）保持不变。从未发布的 2.0.1 候选已被取代；已推送的 `minimal-v2.1.0` tag 保留但未产生 GitHub Release（run `51887485377`：validate/Windows x64/macOS x64 成功，arm64 `macos-14` 两次在分配 runner 前取消、publish 跳过）。2.1.1 修复 macOS arm64 runner 标签。2.1.1 发布说明见 `docs/status/2026-12-26-release-2.1.1.md`。macOS 显式代理和已测试 Gateway 路径的实机验证记录来自 2.0.0；Windows x64 托管 CI 通过但实机验收仍待完成，2.1.1 的 root 隔离/实机门禁尚未重跑。

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot start
```

- HTTP Proxy 是默认支持模式，无需管理员权限；macOS 已有实机验证，Windows 实机验收待完成；托管 CI 不等同实机验收；
- Gateway Beta 仅支持 macOS，需要 root 和用户自行安装的 sing-box；
- 许可与分发：ProxyBot 为 MIT 许可；Gateway Beta 使用用户自行安装、未被 ProxyBot 捆绑或修改的 GPL-3.0 sing-box，操作者需自行遵守其 GPL 要求；已发布 2.0.0 与 2.1.1 macOS 发布包均仅做 SHA-256 校验，未签名、未公证，Gatekeeper 行为取决于下载方式与策略；商业或外部分发前需由合格专业人士复核许可证并完成签名/公证（详见英文分发文档）；
- UDP/QUIC/DNS 当前不解密；
- 详细说明请优先参考英文页面，中文页面仍在补充中。

[快速开始](getting-started.md){ .md-button .md-button--primary }
[Gateway Beta](../gateway-beta.md){ .md-button }
[当前状态](../status.md){ .md-button }
