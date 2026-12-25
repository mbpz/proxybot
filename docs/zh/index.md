# ProxyBot

轻量级 macOS / Windows MITM 流量调试工具，由一个 Rust CLI 和本地 Web UI 组成。2.0.0 已发布 macOS arm64/x64 与 Windows x64 包（`minimal-v2.0.0`）；macOS 显式代理和已测试 Gateway 路径有实机验证记录，Windows x64 已通过托管 CI（测试、打包、Web/CA/HTTP 冒烟），实机验收仍待完成。

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot start
```

- HTTP Proxy 是默认支持模式，无需管理员权限；macOS 已有实机验证，Windows 实机验收待完成；托管 CI 不等同实机验收；
- Gateway Beta 仅支持 macOS，需要 root 和用户自行安装的 sing-box；
- UDP/QUIC/DNS 当前不解密；
- 详细说明请优先参考英文页面，中文页面仍在补充中。

[快速开始](getting-started.md){ .md-button .md-button--primary }
[Gateway Beta](../gateway-beta.md){ .md-button }
[当前状态](../status.md){ .md-button }
