# 快速开始

## 平台状态

| 平台 | 已发布 | 托管 CI | 实机验收 |
| --- | --- | --- | --- |
| macOS arm64/x64 | 2.1.1 归档（`minimal-v2.1.1`） | 通过（`51889312128`；release run `51890630390`） | GitHub-hosted 干净 ARM64 VM 发布安装/系统钥匙串信任 **PASS=87/0**（非物理 Mac）；隔离本机 0.1.13→2.1.1 升级 100/100 + fresh 32/32；真实 Mi 10 显式代理（MIUI 限制保留）；物理 Mac 交互 Gateway/签名待验证；Intel 实机线 Canceled（MIN-10，未通过） |
| Windows x64 | 2.1.1 ZIP（`minimal-v2.1.1`） | 通过（`51889312128`）：测试、打包、Web/CA/HTTP 冒烟 | Canceled — 硬件不可用（MIN-9，未通过）；未做实机代理/CA/防火墙检查 |

**2.1.1 已发布**为 `minimal-v2.1.1`（GitHub Release `ProxyBot CLI v2.1.1`，2026-12-26T03:49:54Z 发布），包含 macOS arm64/x64 与 Windows x64 包。托管 CI run `51889312128`、Pages run `51889312113`、tag release run `51890630390` 均成功（arm64 首次因 macOS 容量排队 15 分钟后取消，同一 job 重跑成功）；全部 10 个资产与 `.sha256` 及 GitHub API digest 核对通过。它取代从未发布的 2.0.1 候选及保留但无 GitHub Release 的 `minimal-v2.1.0` tag（run `51887485377` 中 arm64 `macos-14` 两次在分配 runner 前取消，publish 跳过）。2.1.1 证据：隔离本机 0.1.13→2.1.1 升级 PASS=100/100、fresh 2.1.1+purge PASS=32/32；真实 Mi 10 同 LAN 显式代理 HTTP/HTTPS（Chrome + Android 用户 CA 成功；MIUI HTTPS 限制保留）；GitHub-hosted ephemeral macOS 26.7.3 ARM64 VM root Gateway 子集 PASS=54/0（不是物理 Mac；sleep/wake、Wi-Fi/CIDR、真实手机 Gateway 未覆盖）；另有一次性干净 ARM64 VM run `51904935024` 验证发布资产安装、System Keychain 信任与产品卸载清理 **PASS=87/0**（非物理 Mac）。Windows 实机（MIN-9）与 Intel 实机（MIN-10）因硬件不可用已取消，未通过且不再列为待做。交互式物理 Mac Gateway、签名/Gatekeeper 仍待验证。详见 `docs/status/2026-12-26-min11-clean-host-validation.md` 与 `docs/status/2026-12-26-release-2.1.1.md`。

托管 CI 运行在托管 runner 上，不等同于实机验收。

## 许可、签名与分发

ProxyBot 为 MIT 许可。Gateway Beta 需要用户自行安装 GPL-3.0 的 sing-box；ProxyBot 不捆绑、不分发、不修改 sing-box，操作者需自行遵守其 GPL 要求。文档记录的验证基线为 v1.14.4，但运行时代码不强制校验精确版本/构建标签（仅检查二进制路径并运行 `sing-box check`）。

已发布 2.0.0 与 2.1.1 macOS 发布包均仅做 SHA-256 校验，**未做 Developer ID 签名，也未公证**；Gatekeeper 是否告警或拦截取决于下载方式、隔离属性与主机策略。商业或面向外部用户分发前，需由合格专业人士复核许可证，并完成签名/公证及干净外部 Mac 验收。详见英文 [分发与签名边界](../legal/sing-box.md)。

## 安装

macOS：

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version
```

默认安装到 `~/.local/bin`。

Windows x64：2.1.1 CLI Release 已发布 `proxybot-min-x86_64-pc-windows-msvc.zip`
及对应 `.sha256`；托管 CI 已通过测试、打包、Web/CA 启动与显式 HTTP 代理冒烟，
但 Windows x64 实机线（MIN-9）因硬件不可用已取消——未通过且不再列为待做。用 PowerShell `Get-FileHash -Algorithm SHA256` 核对后解压，
运行 `proxybot.exe start`。完整命令和验收边界见[英文安装指南](../getting-started.md)。

## HTTP Proxy

```bash
proxybot start
```

设备 Wi-Fi HTTP 代理设为 `<电脑局域网 IP>:8088`，在设备上打开
`http://<电脑局域网 IP>:8090/` 安装并信任 CA，然后访问 `https://example.com`。

完成后关闭设备代理、Ctrl+C 停止，并移除测试 CA。

Gateway Beta 仅支持 macOS 且需要 sing-box，详见英文 [Gateway Beta](../gateway-beta.md)。
