# ProxyBot

轻量级 macOS / Windows MITM 流量调试工具，由一个 Rust CLI 和本地 Web UI 组成。当前已发布版本为 **2.1.1**（GitHub Release `ProxyBot CLI v2.1.1`，tag `minimal-v2.1.1`，2026-12-26T03:49:54Z 发布）；macOS arm64/x64 与 Windows x64 包全部 10 个资产已下载并与 `.sha256` 及 GitHub API digest 核对通过，托管 CI run `51889312128`、Pages run `51889312113`、release run `51890630390` 均成功（arm64 首次排队取消后同一 job 重跑成功）。之前已发布的 2.0.0（`minimal-v2.0.0`）保持不变。从未发布的 2.0.1 候选已被取代；已推送的 `minimal-v2.1.0` tag 保留但未产生 GitHub Release（run `51887485377`：validate/Windows x64/macOS x64 成功，arm64 `macos-14` 两次在分配 runner 前取消、publish 跳过）。2.1.1 修复 macOS arm64 runner 标签。2.1.1 发布说明见 `docs/status/2026-12-26-release-2.1.1.md`。2.1.1 证据：隔离本机 0.1.13→2.1.1 升级 PASS=100/100、fresh 2.1.1+purge PASS=32/32；真实 Mi 10 同 LAN 显式代理 HTTP/HTTPS（Chrome + Android 用户 CA 成功；MIUI HTTPS 限制；不等同 Gateway 手机路径）；GitHub-hosted ephemeral macOS 26.7.3 ARM64 VM root Gateway 子集 PASS=54/0（不是物理 Mac；交互 sleep/wake、Wi-Fi/CIDR、真实手机 Gateway 未覆盖）；一次性干净 ARM64 VM run `51904935024` 验证发布安装与 System Keychain 信任/产品清理 PASS=87/0（非物理 Mac）。Windows 实机（MIN-9）与 Intel 实机（MIN-10）因硬件不可用已取消，未通过且不再列为待做。物理 Mac 交互 Gateway/签名仍待验证。

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot start
```

- HTTP Proxy 是默认支持模式，无需管理员权限；macOS 与真实 Mi 10 显式代理有实机证据；Windows 实机线（MIN-9）与 Intel 实机线（MIN-10）因硬件不可用取消，未通过；托管 CI 不等同实机验收；
- Gateway Beta 仅支持 macOS，需要 root 和用户自行安装的 sing-box；
- 许可与分发：ProxyBot 为 MIT 许可；Gateway Beta 使用用户自行安装、未被 ProxyBot 捆绑或修改的 GPL-3.0 sing-box，操作者需自行遵守其 GPL 要求；已发布 2.0.0 与 2.1.1 macOS 发布包均仅做 SHA-256 校验，未签名、未公证，Gatekeeper 行为取决于下载方式与策略；商业或外部分发前需由合格专业人士复核许可证并完成签名/公证（详见英文分发文档）；
- UDP/QUIC/DNS 当前不解密；
- 详细说明请优先参考英文页面，中文页面仍在补充中。

[快速开始](getting-started.md){ .md-button .md-button--primary }
[Gateway Beta](../gateway-beta.md){ .md-button }
[当前状态](../status.md){ .md-button }
