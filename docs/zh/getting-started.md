# 快速开始

## 平台状态

| 平台 | 已发布 | 托管 CI | 实机验收 |
| --- | --- | --- | --- |
| macOS arm64/x64 | 2.0.0 归档（`minimal-v2.0.0`） | 通过（`41450530110`） | 显式代理（iPhone Safari/WeChat）与已测试 Gateway 路径已验证；干净外部 Mac / Intel 实机安装仍待验证 |
| Windows x64 | 2.0.0 ZIP（`minimal-v2.0.0`） | 通过（`41450530110`）：测试、打包、Web/CA/HTTP 冒烟 | 待完成：实机代理、CA 页面/信任、HTTPS、防火墙与卸载检查 |

**2.1.1 恢复候选**（Cargo 版本 2.1.1）已本地准备，尚未打 tag 或发布，并取代从未发布的 2.0.1 候选、修复 macOS arm64 release/trial runner 为受支持的 `macos-latest`。已推送的 `minimal-v2.1.0` tag 保留但未产生 GitHub Release（run `51887485377`：validate/Windows x64/macOS x64 成功，arm64 `macos-14` 两次在分配 runner 前取消，publish 跳过）。预版本升级源码 `1b13a9b` 的托管 CI run `51883317657` 已通过 macOS/Windows；最终 2.1.1 版本 commit 的 CI、Release 资产、Windows/Intel/物理手机实机验收和 root 隔离 macOS Gateway 验证仍待完成。详见 `docs/status/2026-12-26-release-2.1.1.md`。

托管 CI 运行在托管 runner 上，不等同于实机验收。

## 许可、签名与分发

ProxyBot 为 MIT 许可。Gateway Beta 需要用户自行安装 GPL-3.0 的 sing-box；ProxyBot 不捆绑、不分发、不修改 sing-box，操作者需自行遵守其 GPL 要求。文档记录的验证基线为 v1.14.4，但运行时代码不强制校验精确版本/构建标签（仅检查二进制路径并运行 `sing-box check`）。

已发布 2.0.0 与已准备的 2.1.1 macOS 发布包均仅做 SHA-256 校验，**未做 Developer ID 签名，也未公证**；Gatekeeper 是否告警或拦截取决于下载方式、隔离属性与主机策略。商业或面向外部用户分发前，需由合格专业人士复核许可证，并完成签名/公证及干净外部 Mac 验收。详见英文 [分发与签名边界](../legal/sing-box.md)。

## 安装

macOS：

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version
```

默认安装到 `~/.local/bin`。

Windows x64：2.0.0 CLI Release 已发布 `proxybot-min-x86_64-pc-windows-msvc.zip`
及对应 `.sha256`；托管 CI 已通过测试、打包、Web/CA 启动与显式 HTTP 代理冒烟，
但实机验收仍待完成。用 PowerShell `Get-FileHash -Algorithm SHA256` 核对后解压，
运行 `proxybot.exe start`。完整命令和验收边界见[英文安装指南](../getting-started.md)。

## HTTP Proxy

```bash
proxybot start
```

设备 Wi-Fi HTTP 代理设为 `<电脑局域网 IP>:8088`，在设备上打开
`http://<电脑局域网 IP>:8090/` 安装并信任 CA，然后访问 `https://example.com`。

完成后关闭设备代理、Ctrl+C 停止，并移除测试 CA。

Gateway Beta 仅支持 macOS 且需要 sing-box，详见英文 [Gateway Beta](../gateway-beta.md)。
