# ProxyBot 2.0.0：产品审查与接手交接

审查日期：**2026-11-19**（Asia/Shanghai） · 范围：当前 `main`、CLI、内嵌看板、平台网络生命周期、安装包与发布、用户文档。

**接手结论：**2.0.0 已发布 macOS ARM64、macOS Intel、Windows x64 三种包。建议优先修复两处 P1：看板复制 cURL 的 shell 转义，以及 macOS Gateway 停止后恢复网络失败仍返回成功。Windows 已通过托管 CI 的包和基本运行验证，手机接入、HTTPS 解密与防火墙体验仍待实机验收。下文的审查问题是源码确认的行为，验证记录另列。

## 1. 从哪里接手

| 项目 | 当前状态 |
| --- | --- |
| 工作基线 | 本地 `main` 与远端 `main` 均为 `3bf6f3fbb1a61864b138e4001a0879f0c18930b1`。审查启动时工作区干净。 |
| 发布基线 | [`minimal-v2.0.0`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.0.0) 指向 `1fa466efb6fde588f4eef7f0fcf3c6e606b0e183`，已于 2026-11-02 21:23:22（北京时间）正式发布。版本由 [`minimal/Cargo.toml`](minimal/Cargo.toml) 声明。 |
| 发布后变更 | 从标签到审查基线只有 [`release-checklist.md`](docs/release-checklist.md)、[`roadmap.md`](docs/roadmap.md)、[`status.md`](docs/status.md) 变动。 |
| 活跃产品 | 唯一活跃的产品入口在 [`minimal/`](minimal/)。Rust CLI 内嵌本地网页，旧 Tauri/React 应用已经移除。历史 ADR 和验收记录保留为背景。`start --gateway` 的旧 pf 实验路径仍在源码中，CLI 已标注不受支持。 |

| 入口 | 环节 |
| --- | --- |
| [`main.rs`](minimal/src/main.rs)、[`platform.rs`](minimal/src/platform.rs) | 平台能力、数据目录和 `start`。默认显式代理 `:8088` 与证书页 `:8090` 在 LAN 可达；看板 `127.0.0.1:8899`、明文 HTTP 转接器 `127.0.0.1:8089` 默认仅监听回环。 |
| [`capture.rs`](minimal/src/capture.rs)、[`ca.rs`](minimal/src/ca.rs)、[`store.rs`](minimal/src/store.rs) | Hudsucker 捕获请求及 WebSocket 事件，本地 CA，SQLite 历史及 HAR。数据目录包含历史、规则和 CA。 |
| [`web.rs`](minimal/src/web.rs)、[`index.html`](minimal/web/index.html) | Axum API、SSE 看板、筛选、详情及导出。 |
| [`gateway_run.rs`](minimal/src/gateway_run.rs)、[`launchd.rs`](minimal/src/launchd.rs) | macOS Gateway Beta 的进程和网络恢复，以及服务管理。Gateway 依赖 root 和另行提供的 sing-box。 |
| [`package.sh`](minimal/package.sh)、[`package.ps1`](minimal/package.ps1)、[`minimal-release.yml`](.github/workflows/minimal-release.yml) | macOS tar.gz、Windows ZIP 与 GitHub 发版。 |

## 2. 平台与验收边界

| 平台 | 2.0.0 交付物 | 已有证据 | 尚需验收 |
| --- | --- | --- | --- |
| macOS ARM64 | `proxybot-min-aarch64-apple-darwin.tar.gz` | 托管 CI、打包发布；本机同版本包 18 项冒烟通过，覆盖安装、HTTP、HTTPS 解密和卸载保留数据。 | 干净环境安装、从 0.1.13 升级并验证原有历史/规则/CA；修复 PB-02 后验证 Gateway 恢复网络。 |
| macOS Intel | `proxybot-min-x86_64-apple-darwin.tar.gz` | 托管构建、测试、打包发布。 | Intel 实机安装、显式代理 HTTPS 和卸载验证。 |
| Windows x64 | `proxybot-min-x86_64-pc-windows-msvc.zip` | 托管 CI 校验 ZIP 和 SHA-256，验证启动、看板、CA 下载、明文 HTTP 抓包。 | Windows 实机解压启动；专用手机跨 LAN 访问 CA 页面并信任 CA 后验证 HTTP/HTTPS；确认私有网络防火墙提示、手动移除及数据保留。 |

Windows 的支持范围是显式代理和本地看板。Gateway、sniff、launchd、CLI 自更新及自卸载没有 Windows 实现。Windows 安装和清理步骤见 [`minimal/README.md`](minimal/README.md#windows-x64)。早期 Gateway、睡眠、Wi-Fi 的实机记录见 [`docs/status/`](docs/status/)；本轮未复跑，不能作为 2.0.0 的验收签收。

## 3. 按优先级处理的发现

### P1 · 优先修复

**PB-01 — 复制 cURL 的内容可能被 shell 解释。** [`index.html:408`](minimal/web/index.html#L408) 用 `JSON.stringify` 包装抓到的 URL、请求头和请求体。JSON 转义不能保证这些值在终端里保持字面量；用户将结果粘贴执行时，可能执行本不属于该 HTTP 请求的 shell 操作。建议先禁用复制入口，或对明确声明的目标 shell 逐参数序列化。验收：带引号、换行及 shell 元字符的无害固定值在目标 shell 中逐字传递；Windows 若提供 PowerShell 复制，单独验证该格式。

**PB-02 — Gateway 恢复网络失败对调用方仍是成功。** [`gateway_run.rs:251`](minimal/src/gateway_run.rs#L251) 会返回恢复错误；但 [`stop`](minimal/src/gateway_run.rs#L634) 在清理旧状态、等待 supervisor 退出及强制停止的分支中，可能记录 `recovery_failed` 后仍返回 `Ok(())`。[`launchd.rs:185`](minimal/src/launchd.rs#L185) 的服务卸载还忽略停止、`bootout` 和部分删除的结果。用户或自动化可能以为网络已经恢复。验收：恢复失败退出非零、保留可重试状态和清晰诊断；重复停止可恢复；在隔离 macOS 上检查 pf 锚点和 IP 转发恢复，服务卸载如有失败应报告真实结果。

### P2 · 发补丁前优先收口

**PB-03 — 手动发版没有绑定标签指向的提交。** [`minimal-release.yml:27`](.github/workflows/minimal-release.yml#L27) 按触发 ref checkout，手动输入版本仅与当前 Cargo 版本比较，[发布步骤](.github/workflows/minimal-release.yml#L155) 却把资产发到计算出的标签。分支与既有标签版本号相同但提交不同时，产物来源可能和标签不同。本次 2.0.0 是标签触发，运行记录匹配对应提交。验收：只保留标签触发，或让校验、各平台构建、发布使用同一个已解析并验证的标签 SHA；不匹配时在构建前失败。

**PB-04 — 捕获连接元数据随运行累积。** [`capture.rs:41`](minimal/src/capture.rs#L41)、[`main.rs:452`](minimal/src/main.rs#L452) 的三个进程共享表按远端 `SocketAddr` 索引，写入后没有对应的连接结束清理或容量上限。长时间抓包会持续累积条目，端口复用还可能读到旧归因。验收：高频连接开关后元数据回到合理上限，重用地址的连接不会沿用上一条连接的 SNI、来源或身份信息。

**PB-05 — 实时消息绕过筛选并干扰翻页。** [`loadRequests`](minimal/web/index.html#L299) 带筛选条件向服务端查列表，但 [`connectStream`](minimal/web/index.html#L555) 会直接把新记录放进当前表。加载更多后，实时消息还会逐条挤掉列表尾部；新记录插入可能使基于 offset 的下一页重复或遗漏。验收：活动筛选下的新记录遵循同一条件，翻页期间持续捕获也无重复或丢项。

**PB-06 — HAR 未提示已截断，按主机导出也没有精确限定主机。** [`har`](minimal/src/store.rs#L516) 复用列表查询的 [`LIMIT`](minimal/src/store.rs#L602)，看板只传筛选条件，所以通常只导出最近 200 条命中；本地最多保留 5,000 条请求。此外，[详情页](minimal/web/index.html#L392) 将主机塞进全文搜索参数 `q`。验收：超过 200 条时导出全部匹配记录，或在界面显式说明范围并支持继续导出；“Export host HAR”只包含所选主机。注意以分批或流式方式处理大响应体。

### P3 · 口径与接手体验

**PB-07 — 发布说明与运行提示有历史状态残留。** [`README.md:8`](README.md#L8)、[`docs/getting-started.md:37`](docs/getting-started.md#L37) 仍把 Windows 包和 CI 写成待发布或待验证；[`docs/status.md:40`](docs/status.md#L40) 对 launchd 同时列出先前通过与待验证。[TLS 看板](minimal/web/index.html#L195) 给 Windows 用户显示 macOS 的例外规则路径，并把 `CertificateUnknown` 当作证书锁定的确定结论。验收：区分已发布、托管 CI 通过、实机通过；按运行时数据目录显示正确路径，错误提示区分可能原因；中英文入口使用同组平台状态。

## 4. 本轮验证记录

| 检查 | 结果与边界 |
| --- | --- |
| `cargo test --manifest-path minimal/Cargo.toml --locked --offline` | 本机 macOS ARM64：10/10 通过。使用已有 Cargo 缓存。 |
| `cargo clippy --manifest-path minimal/Cargo.toml --locked --offline --all-targets -- -D warnings` | 本机 macOS ARM64 通过。 |
| `sh minimal/rc-smoke-test.sh` | 沙箱首次运行因禁止本地端口绑定失败；允许本地监听后复跑，18/18 通过。使用 `minimal/dist` 已有 2.0.0 包及其 SHA-256，临时目录已清理。未重新下载 GitHub 包比对字节。 |
| `mkdocs build --strict` | 成功。仅有插件弃用及部分旧 ADR 未进导航的信息。 |
| GitHub Actions | [main CI `41450530110`](https://github.com/mbpz/proxybot/actions/runs/41450530110)、[标签 CI `41451429358`](https://github.com/mbpz/proxybot/actions/runs/41451429358)、[标签发布 `41451429010`](https://github.com/mbpz/proxybot/actions/runs/41451429010)、[文档 `41454710708`](https://github.com/mbpz/proxybot/actions/runs/41454710708) 均成功。 |
| GitHub 发布资产 | 正式发布，10 个资产：3 个平台包、安装与卸载脚本、5 个 SHA-256 文件。核对了 Release 元数据。 |
| 未覆盖 | Windows 和 Intel 实机、跨 LAN 的手机 HTTPS、0.1.13 升级、Gateway 异常恢复。本轮没有运行需要 root 的 Gateway 脚本。 |

## 5. 接手顺序与退出条件

1. **先修 PB-01、PB-02。** 分开验证看板终端参数和 Gateway 恢复状态。Gateway 交给有隔离 macOS 环境的维护者，参考 [`gateway-lifecycle-test.sh`](minimal/gateway-lifecycle-test.sh) 与 [`gateway-service-lifecycle-test.sh`](minimal/gateway-service-lifecycle-test.sh)。
2. **下次正式打标签前修 PB-03。** 在目标提交上跑完整 [CLI CI](.github/workflows/minimal-ci.yml)，确认各系统打包；用同一标签提交发布，核对 Release 上三种包与校验文件。已有 `minimal-v2.0.0` 保留为历史发布基线。
3. **并行完成实机签收和文档修正。** 按 [`device-validation-template.md`](docs/status/device-validation-template.md) 留下 OS、包名/摘要、测试设备、检查结果与证据。Windows 验收至少覆盖安装、私有网络、CA 下载与信任、HTTP/HTTPS 看板记录、清理后历史数据仍在；完成后同步中英文快速入门和 [`release-checklist.md`](docs/release-checklist.md)。
4. **接着修 PB-04 至 PB-06。** 分别验证长时运行、实时筛选和分页、完整 HAR；补上对应的行为回归，避免把它们合成一次难以定位问题的改动。

退出条件：P1 有有效行为验证，发布提交与标签一致，三种包有可追溯校验记录，平台支持文案准确反映实机验收结果。本次交接只新增本文档。
