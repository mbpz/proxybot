# 快速开始

## 平台状态

| 平台 | 已发布 | 托管 CI | 实机验收 |
| --- | --- | --- | --- |
| macOS arm64/x64 | 2.0.0 归档（`minimal-v2.0.0`） | 通过（`41450530110`） | 显式代理（iPhone Safari/WeChat）与已测试 Gateway 路径已验证；干净外部 Mac / Intel 实机安装仍待验证 |
| Windows x64 | 2.0.0 ZIP（`minimal-v2.0.0`） | 通过（`41450530110`）：测试、打包、Web/CA/HTTP 冒烟 | 待完成：实机代理、CA 页面/信任、HTTPS、防火墙与卸载检查 |

托管 CI 运行在托管 runner 上，不等同于实机验收。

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
