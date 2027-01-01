# ProxyBot

轻量级 macOS / Windows MITM 流量调试工具，由一个 Rust CLI 和本地 Web UI 组成。**最新已发布**版本为 **2.3.0**（GitHub Release `ProxyBot CLI v2.3.0`，tag `minimal-v2.3.0`，2027-01-01T06:58:33Z 发布；含 macOS arm64/x64、Windows x64 ZIP、校验和、install/uninstall、release manifest 与 unsigned 报告）；它是包含 Rust WireGuard Gateway RC opt-in 的未签名开源社区版，Gateway 保持 Beta，旧默认 SingBox Beta 兼容；物理矩阵未完成；不声称 Apple 签名/公证/Gatekeeper。历史 **2.1.1**（`minimal-v2.1.1`，2026-12-26T03:49:54Z 发布）早于 Gateway 代码并保持不变；其 10 个资产与 `.sha256`/GitHub API digest 核对通过，托管 CI run `51889312128`、Pages run `51889312113`、release run `51890630390` 均成功。2.0.0（`minimal-v2.0.0`）保持不变；`minimal-v2.1.0` tag 无 GitHub Release（run `51887485377` arm64 `macos-14` 取消）。历史 2.1.1 发布说明见 `docs/status/2026-12-26-release-2.1.1.md`。2.1.1 证据：隔离本机 0.1.13→2.1.1 升级 PASS=100/100、fresh 2.1.1+purge PASS=32/32；真实 Mi 10 同 LAN 显式代理 HTTP/HTTPS（Chrome + Android 用户 CA 成功；MIUI HTTPS 限制；不等同 Gateway 手机路径）；GitHub-hosted ephemeral macOS 26.7.3 ARM64 VM root Gateway 子集 PASS=54/0（不是物理 Mac；交互 sleep/wake、Wi-Fi/CIDR、真实手机 Gateway 未覆盖）；一次性干净 ARM64 VM run `51904935024` 验证发布安装与 System Keychain 信任/产品清理 PASS=87/0（非物理 Mac）。Windows 实机（MIN-9）与 Intel 实机（MIN-10）因硬件不可用已取消，未通过且不再列为待做。交互式物理 Mac Gateway 仍待验证；开源社区版（ADR-0020）不再要求/声称 Apple Developer ID、公证或 Gatekeeper；社区 macOS 包为 unsigned / 未 Developer ID 签名 / 未公证（arm64 链接器 ad-hoc 链接签名不是 Apple 签名）。

2.3.0 在 Gateway RC 之外纳入 M1 逐类 TUN/原生 WireGuard L3/L4 观测、无负载流证据、IPv4/IPv6 转发证明和 Lite/Desktop 共享 profile；Desktop 当前包为 `desktop-v0.0.2-preview.2`（2027-01-01T07:01:35Z 发布的未签名社区 prerelease），内置同提交的 Lite 2.3.0 sidecar。Desktop 仍不是签名/公证稳定版，Windows Desktop 仍只有编译边界。

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot start
```

- HTTP Proxy 是默认支持模式，无需管理员权限；macOS 与真实 Mi 10 显式代理有实机证据；Windows 实机线（MIN-9）与 Intel 实机线（MIN-10）因硬件不可用取消，未通过；托管 CI 不等同实机验收；
- Gateway 保持 Beta（MIN-26 决策 / ADR-0020）：WireGuard 为 Release Candidate opt-in（`--transport wireguard`，无需 root/TUN/pf/sing-box），旧默认仍为 SingBox Beta 兼容（root + 用户自行提供的 sing-box），显式 `--transport singbox` 为回退；无 GA/默认切换；物理设备矩阵未覆盖（MIN-24 建议 Canceled/非阻塞）；已发布 `minimal-v2.3.0`（源码版本 2.3.0）和当前源码/本地未签名社区包包含 Gateway RC；历史 2.1.1 早于该代码；普通 Wi‑Fi-only 网关在 Xiaomi/MIUI Android 13 实测需进入 Wi‑Fi 详情 → IP 设置 → 静态，填同网段且未被占用的手机 IP、路由器/网关 = Mac 局域网 IP、DNS = 原路由器/DHCP 下发值，HTTP 代理关闭、VPN 关闭，测试后改回 DHCP/自动；手机侧无需 root/ADB 或改路由器；显式 HTTP 代理只需手动代理并保持 DHCP；
- 许可与分发：ProxyBot 为 MIT 许可；Gateway Beta 使用用户自行安装、未被 ProxyBot 捆绑或修改的 GPL-3.0 sing-box，操作者需自行遵守其 GPL 要求；开源社区版（ADR-0020）不上架 App Store，不要求也不声称 Developer ID 签名/公证/Gatekeeper；已发布的 2.0.0/2.1.1/2.2.0/2.3.0 社区 macOS 包均为 unsigned / 未 Developer ID 签名 / 未公证（arm64 链接器 ad-hoc 签名不是 Apple 签名）；6 个许可文本 UNKNOWN 保留，非法律 clearance；商业/捆绑/修改 GPL 分发前建议合格专业人士复核（详见英文分发文档）；
- UDP/QUIC/DNS 当前不解密；M1 对进入 Gateway TUN 的范围内流量记录逐类 L3/L4 和无负载流证据，HTTP/HTTPS/WSS 明文仅在客户端信任用户 CA 且不 pinning 时成立；
- 详细说明请优先参考英文页面，中文页面仍在补充中。

[快速开始](getting-started.md){ .md-button .md-button--primary }
[Gateway Beta](../gateway-beta.md){ .md-button }
[当前状态](../status.md){ .md-button }
