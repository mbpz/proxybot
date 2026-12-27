# ProxyBot

轻量级 macOS / Windows MITM 流量调试工具，由一个 Rust CLI 和本地 Web UI 组成。源码版本 **2.2.0** 已为即将生成的 `minimal-v2.2.0` 未签名社区版发布准备（包含 Rust WireGuard Gateway RC；Gateway 保持 Beta，旧默认 SingBox Beta 兼容；物理矩阵未完成；不声称 Apple 签名/公证/Gatekeeper）；tag/CI 发布由监督执行，尚未发生。当前**最新已发布**版本为 **2.1.1**（GitHub Release `ProxyBot CLI v2.1.1`，tag `minimal-v2.1.1`，2026-12-26T03:49:54Z 发布）；macOS arm64/x64 与 Windows x64 包全部 10 个资产已下载并与 `.sha256` 及 GitHub API digest 核对通过，托管 CI run `51889312128`、Pages run `51889312113`、release run `51890630390` 均成功（arm64 首次排队取消后同一 job 重跑成功）。之前已发布的 2.0.0（`minimal-v2.0.0`）保持不变。从未发布的 2.0.1 候选已被取代；已推送的 `minimal-v2.1.0` tag 保留但未产生 GitHub Release（run `51887485377`：validate/Windows x64/macOS x64 成功，arm64 `macos-14` 两次在分配 runner 前取消、publish 跳过）。2.1.1 修复 macOS arm64 runner 标签。2.1.1 发布说明见 `docs/status/2026-12-26-release-2.1.1.md`。2.1.1 证据：隔离本机 0.1.13→2.1.1 升级 PASS=100/100、fresh 2.1.1+purge PASS=32/32；真实 Mi 10 同 LAN 显式代理 HTTP/HTTPS（Chrome + Android 用户 CA 成功；MIUI HTTPS 限制；不等同 Gateway 手机路径）；GitHub-hosted ephemeral macOS 26.7.3 ARM64 VM root Gateway 子集 PASS=54/0（不是物理 Mac；交互 sleep/wake、Wi-Fi/CIDR、真实手机 Gateway 未覆盖）；一次性干净 ARM64 VM run `51904935024` 验证发布安装与 System Keychain 信任/产品清理 PASS=87/0（非物理 Mac）。Windows 实机（MIN-9）与 Intel 实机（MIN-10）因硬件不可用已取消，未通过且不再列为待做。交互式物理 Mac Gateway 仍待验证；开源社区版（ADR-0020）不再要求/声称 Apple Developer ID、公证或 Gatekeeper；社区 macOS 包为 unsigned / 未 Developer ID 签名 / 未公证（arm64 链接器 ad-hoc 链接签名不是 Apple 签名）。

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot start
```

- HTTP Proxy 是默认支持模式，无需管理员权限；macOS 与真实 Mi 10 显式代理有实机证据；Windows 实机线（MIN-9）与 Intel 实机线（MIN-10）因硬件不可用取消，未通过；托管 CI 不等同实机验收；
- Gateway 保持 Beta（MIN-26 决策 / ADR-0020）：WireGuard 为 Release Candidate opt-in（`--transport wireguard`，无需 root/TUN/pf/sing-box），旧默认仍为 SingBox Beta 兼容（root + 用户自行提供的 sing-box），显式 `--transport singbox` 为回退；无 GA/默认切换；物理设备矩阵未覆盖（MIN-24 建议 Canceled/非阻塞）；源码版本 2.2.0（即将生成的 `minimal-v2.2.0`）和当前源码/本地未签名社区包包含 Gateway RC；已发布 2.1.1 早于该代码；
- 许可与分发：ProxyBot 为 MIT 许可；Gateway Beta 使用用户自行安装、未被 ProxyBot 捆绑或修改的 GPL-3.0 sing-box，操作者需自行遵守其 GPL 要求；开源社区版（ADR-0020）不上架 App Store，不要求也不声称 Developer ID 签名/公证/Gatekeeper；已发布及即将发布的 2.2.0 社区 macOS 包均为 unsigned / 未 Developer ID 签名 / 未公证（arm64 链接器 ad-hoc 签名不是 Apple 签名）；6 个许可文本 UNKNOWN 保留，非法律 clearance；商业/捆绑/修改 GPL 分发前建议合格专业人士复核（详见英文分发文档）；
- UDP/QUIC/DNS 当前不解密；
- 详细说明请优先参考英文页面，中文页面仍在补充中。

[快速开始](getting-started.md){ .md-button .md-button--primary }
[Gateway Beta](../gateway-beta.md){ .md-button }
[当前状态](../status.md){ .md-button }
