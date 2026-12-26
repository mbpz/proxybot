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

---

# 2.0.1 稳定性批次交接（2026-12-25，2026-12-26 rebase 集成）

**接交状态：** 本地候选已完成并分组提交；**未 push、未创建/移动 tag、未发布
GitHub Release**。最新已发布版本仍是 `minimal-v2.0.0`（2.0.0，tag commit
`1fa466efb6fde588f4eef7f0fcf3c6e606b0e183`），该 tag/Release 未修改。

**工作树与基线：** `.agents/worktrees/dsh-ce7a710d-e7ff`。于 2026-12-26 已将
四个提交 rebase 到 `main@11966dc`（Claude 的 MIN-5/6/7/8/13/14 / 2.1 线），
并 fast-forward 同步到本地 `main@8f3caf0`（含集成合并与证据口径文档），
同时保留 connection-scoped metadata、过滤 SSE + 稳定游标、流式全量/精确 host
HAR、TLS/UI 修正与本批 2.0.1 稳定性改动；文档证据口径已合并。

**提交（按 issue 分组）：**

| 提交 | 范围 |
| --- | --- |
| `682d683`（旧 `629c2e7`） | MIN-2 / PB-01：复制 cURL 逐参数安全序列化、真实 sh/zsh argv 测试、不可编码内容 fail closed、Windows 隐藏 |
| `c43aad2`（旧 `5b88262`） | MIN-3 / PB-02：Gateway stop/supervisor/uninstall-service 真实失败、`recovery_failed` 保留、清理聚合与幂等重试、故障注入测试 |
| `70bea9e`（旧 `89d601b`） | MIN-4 / PB-03：tag push 唯一发布入口、validate/build/publish 同一 tag commit、独立只读试构建 workflow、validator 测试 |
| `6b4d249`（旧 `9456e9b`） | MIN-12：版本 2.0.1、CHANGELOG、发布说明、release checklist、状态口径与本交接记录；合并 2.1 文档与证据 |

**针对性加固提交（2026-12-26，均在同步后的 main 之上）：**

| 提交 | 范围 |
| --- | --- |
| `c07a707` | MIN-3：supervisor/child PID 归属（命令/启动令牌/config 路径）在每次 TERM/SIGKILL 前复核，失配不发信号，校验失败保留可重试诊断 |
| `19083a2` | MIN-3：supervisor 报告 `recovery_failed` 退出后同次 stop 继续清理子进程与网络恢复；独立确认 child 已退出，失败保持可重试，成功才 stopped |
| `b8c8c3e` | MIN-2：旧 schema 迁移 fixture、本地真实 curl HTTP server 集成测试、非默认端口/匹配 Host 保留、歧义 Host fail-closed 与限制说明 |
| `384746e` | MIN-4：macOS CI 固定 setup-python 3.12；记录 tag 不可变/保护 ruleset 为外部维护者门禁 |
| `b5a6339` | 文档/证据计数与本地包 SHA 更新（该提交时 53/53 Rust、10/10 cURL Node） |
| `912ee93` | B1：所有 `ps` 读取固定 C/UTC 环境（capture/校验同路径），lstart 缺失/ps 错误不误报 Gone；`ps` 环境与归属回归测试；IPv6 authority 方括号修复、curlrc 隔离测试与文档 |
| `72db720` | Windows CI 守卫：`posixRealShellsFor(platform, probe)` 使 win32 不进入 POSIX real-shell/shim/PATH 分支，其余 zsh/curl 探针同样走平台 helper；补齐纯测试与 CI 证据文档 |
| `1b13a9b` | Windows smoke API 契约修复：PowerShell 过滤分页对象 `$page.items`（items/host/status）；validator 守卫断言 workflow 不再将 `/api/requests` 当顶层数组。已推送到 origin/main，run 51883317657 macOS/Windows 全成功 |

**托管 CI 记录（2026-12-26）：** 最终 run `51883317657`（head `1b13a9b`，已推送
到 `origin/main`）的 macOS job「Minimal CLI tests and package」与 Windows job
「Windows CLI tests and package」均成功；Windows 的 cURL、Rust Test、Build
package、Verify archive and CLI、显式代理冒烟和分页 `/api/requests` 历史断言均
通过，Pages run `51883317666` 也成功。此前 run `51877859145` 的 Windows cURL
test guard 由 `72db720` 修复；run `51882193371` 中 Windows 前序步骤通过、仅旧
smoke 数组断言失败，由 `1b13a9b` 修复。当前已通过 hosted CI，但尚未创建或推送
release tag，也未发布 GitHub Release。

**本地验证（macOS 27.3.1 arm64，uid 501 非 root）：**

| 检查 | 结果 |
| --- | --- |
| `CARGO_HOME="$PWD/.cache-cargo" cargo test --locked --offline --manifest-path minimal/Cargo.toml` | 55/55 通过（含 Claude 的 metadata/游标/HAR 测试、cURL 相关 store 测试；Gateway 故障注入均为 fake-system，不触碰真实 pf/TUN/launchd） |
| `CARGO_HOME="$PWD/.cache-cargo" cargo clippy --locked --offline --manifest-path minimal/Cargo.toml --all-targets -- -D warnings` | 通过 |
| `node --test minimal/web/curl.test.mjs` | 12/12 通过（含真实 sh/zsh 传给 PATH 中 curl shim 的 argv 测试） |
| `node minimal/web/tls-hints.test.cjs` | 5 通过 |
| `node minimal/web/ui-regression.test.cjs` | 3 通过 |
| `bash .github/scripts/test-validate-release-tag.sh` | PASS=10 |
| `CARGO_NET_OFFLINE=true CARGO_HOME="$PWD/.cache-cargo" sh minimal/package.sh` | 生成 2.0.1 macOS arm64 本地包（非发布资产） |
| `sh minimal/rc-smoke-test.sh` | 18/18 通过（集成后本地 2.0.1 包；SHA-256 `21122acd8605f6a5b5bfa8f5e8031abad7917c52bb9085604b98c22f6c387a10`） |

**证据文档：**

- [`docs/status/2026-12-25-min3-gateway-recovery.md`](docs/status/2026-12-25-min3-gateway-recovery.md)
- [`docs/status/2026-12-25-min4-release-tag-binding.md`](docs/status/2026-12-25-min4-release-tag-binding.md)
- [`docs/status/2026-12-25-release-2.0.1.md`](docs/status/2026-12-25-release-2.0.1.md)
- [`docs/release-checklist.md`](docs/release-checklist.md)

**仍需交回/阻塞发布的验收：**

- 2.0.1 候选 commit 的托管 Minimal CLI CI（本批未 push，未运行）；tag-only release
  workflow 与真实资产校验（未打 tag、未发布）。
- 隔离 root macOS：Gateway lifecycle/launchd/service 脚本，pf anchor、TUN、
  forwarding=0、Mac/手机网络恢复；`PROXYBOT_RECOVERY_FAIL=1` 失败、重试、重复
  stop、崩溃后卸载。命令见 MIN-3 状态文档；本环境 uid 501 未执行。
- 2.0.1 实机验收：macOS ARM64 干净安装与旧数据升级、macOS Intel、Windows x64
  （代理/CA/HTTPS/防火墙/卸载与数据保留）、物理手机 HTTP/HTTPS。CI 不能代替这些。
  已发布 2.0.0 资产另有一份隔离本机 arm64 部分验证记录
  （`docs/status/device-validation-2026-12-25.md`：干净安装/显式代理/卸载保留
  60/60，隔离 0.1.13 → 2.0.0 升级 66/66，PARTIAL PASS）；它不等同于 2.0.1
  验收，也不覆盖独立外部 Mac、真实手机/远程 LAN、系统钥匙串或 root/Gateway。
- 干净外部 Mac 的 GitHub 发布资产下载验收；2.0.0 旧 lifecycle 记录不能作为 2.0.1
  签收。

**下一步建议：** 候选 `1b13a9b` 已推送到 `origin/main`，hosted CI 已通过；发布
前仍需确认 2.0.1 候选叠在 unreleased 2.1 代码上时的最终版本号与范围，并完成
隔离 macOS 与实机验收。随后从经维护者确认、与最终 Cargo 版本一致的 tested
commit 推送 annotated release 标签并核对发布资产；不要用手工试构建 workflow
发布，也不要改写 `minimal-v2.0.0`。

---

# 2.1.0 正式定版准备交接（2026-12-26）

**路线决定：** 采用路线 A。监督已确认将当前 `main` 正式定版为 **2.1.0**；
此前准备的 **2.0.1 候选从未打 tag/发布，已被 2.1.0 取代**。发布口径允许在
root/实机门禁仍未完成的前提下发布，但必须在 release notes、README、checklist、
Linear 如实披露“Gateway Beta、unsigned/unnotarized、Windows/Intel/phone 未实机、
root 隔离验证未做”，绝不勾选未完成项或冒充通过。

**当前状态：** 本地定版收口完成（版本号、CHANGELOG、release notes、状态/入口/
checklist/HANDOFF 等）；**未 push、未创建/移动 tag、未发布 Release**。最新已发布
版本仍是 `minimal-v2.0.0`（2.0.0，commit
`1fa466efb6fde588f4eef7f0fcf3c6e606b0e183`），该 tag/Release 未修改。目标 tag 为
**`minimal-v2.1.0`**（annotated），触发点必须是最终 CI 通过的 2.1.0 版本 commit。

**版本与文档定版：**

- `minimal/Cargo.toml` 与 `minimal/Cargo.lock`（`proxybot-min`）升级为 **2.1.0**；
  CLI `--version` 与 `proxybot update --version` 帮助示例仍来自
  `env!("CARGO_PKG_VERSION")`，已确认 `proxybot --version` 输出 `proxybot 2.1.0`。
- `minimal/CHANGELOG.md` 的 `[2.1.0] — 2026-12-26` 合并原 2.1 工作与 2.0.1 的
  MIN-2/MIN-3/MIN-4（PB-01/02/03）修复，保留 2.1 质量条目（连接级 metadata、
  SSE/游标、HAR、TLS/平台文案、ADR-0013/0014 等）；保留 `[2.0.1] — ...
  (unpublished; superseded by 2.1.0)` 历史说明。
- 新增 `docs/status/2026-12-26-release-2.1.0.md` 作为当前发布说明/证据与发布后
  证据更新流程；旧 `docs/status/2026-12-25-release-2.0.1.md` 顶部标明
  UNPUBLISHED/被 2.1.0 取代；MIN-3/MIN-4 证据文档加历史说明。
- 更新 `docs/status.md`、`docs/roadmap.md`、`docs/release-checklist.md`、README /
  minimal README、中英文 index/getting-started、`docs/releasing.md`、
  `docs/gateway-beta.md`、`docs/legal/sing-box.md`、`minimal/THIRD_PARTY.md`；
  保留 ADR-0013/0014、2.0.0 device-validation 与签名/GPL/限制口径。
- 当前未发布前“最新 Release 仍为 2.0.0”；checklist 中最终 2.1.0 版本 commit 的
  hosted CI、tag/Release、资产核对继续未勾选；root/实机门禁仍未完成。

**托管 CI 事实：** 预版本升级源码 `1b13a9b`（`origin/main`，2026-12-26）的
Minimal CLI CI run `51883317657` macOS/Windows 全成功，Pages run `51883317666`
成功。该 run 是 pre-bump 证据；**包含 2.1.0 版本号/文档的最终版本 commit 尚未
push，尚无其 hosted CI run**，因此 checklist 的 exact-final-commit CI 仍为未勾选。

**本地验证（macOS 27.3.1 arm64，uid 501 非 root）：**

| 检查 | 结果 |
| --- | --- |
| `CARGO_HOME="$PWD/.cache-cargo" cargo test --locked --offline --manifest-path minimal/Cargo.toml` | 55/55 通过 |
| `CARGO_HOME="$PWD/.cache-cargo" cargo clippy --locked --offline --manifest-path minimal/Cargo.toml --all-targets -- -D warnings` | 通过 |
| `node --test minimal/web/curl.test.mjs` | 12/12 通过 |
| `node minimal/web/tls-hints.test.cjs` | 5 通过 |
| `node minimal/web/ui-regression.test.cjs` | 3 通过 |
| `bash .github/scripts/test-validate-release-tag.sh` | PASS=10 |
| `CARGO_NET_OFFLINE=true CARGO_HOME="$PWD/.cache-cargo" sh minimal/package.sh` | 本地 2.1.0 macOS arm64 包；`proxybot --version` = `proxybot 2.1.0` |
| `sh minimal/rc-smoke-test.sh` | 18/18 通过；本地包 SHA-256 `bd03e3ffff612d8e9ed26f330029be104b6d54f7a42b0e75b859e4790edc71c5`（非发布资产） |
| `mkdocs build --strict` / workflow YAML 解析 | 见最终验证结果（均通过） |

**后续步骤（尚未执行）：**

1. push 本定版 commit 到 `origin/main` 并等待其精确 commit 的 Minimal CLI CI
   macOS/Windows 成功；记录 run URL/head SHA。
2. 在该 CI-tested commit 上创建并 push annotated **`minimal-v2.1.0`**（不要改
   `minimal-v2.0.0`），等待 tag 触发 `minimal-release.yml` validate/build/publish
   全部成功；核对三个平台包 + install/uninstall 脚本的下载 SHA-256。
3. 将 tag、commit、workflow/Pages run URL、资产 SHA、证据层级写入
   `docs/status/2026-12-26-release-2.1.0.md` / `docs/status.md` / checklist /
   HANDOFF，并按监督授权更新 Linear MIN-4/MIN-12；只勾实际完成项，root/实机/
   签名仍未完成项保持未完成并如实披露。
4. 不要手工 trial build 发布，不改写任何已有 tag/Release。

---

# 2.1.1 发布恢复交接（2026-12-26）

**状态：** 本地恢复准备完成；**未 push、未创建/移动 tag、未发布 Release**。
监督决定：不删除/移动已推送的 **`minimal-v2.1.0`**，不手工造 Release；采用补丁
版本 **2.1.1** 作为实际发布候选，修复 arm64 release runner 标签后重新走
tag-only release，并保留 2.1.0 失败审计记录。最新已发布版本仍为 2.0.0
（`minimal-v2.0.0`，commit `1fa466efb6fde588f4eef7f0fcf3c6e606b0e183`）。

**2.1.0 失败事实（保留记录）：** `minimal-v2.1.0` 已推送，release run
`51887485377` 中 validate 成功、Windows x64 成功、macOS x64 成功；但 Build
arm64（labels `["macos-14"]`）两次在分配 runner 前立即 cancelled（runner_name
空、无 steps），publish skipped，**无 GitHub Release、无 Release 资产**。tag
保持不动，不能当作已发布。

**2.1.1 变更：**

- `.github/workflows/minimal-release.yml` 与 `minimal-trial-build.yml` 的
  arm64 runner 从 `macos-14` 改为受支持且 CI 已成功使用的 `macos-latest`；
  x64 继续 `macos-15-intel`，Windows 继续 `windows-latest`；tag/commit 绑定、
  构建/发布权限和步骤不变。
- `.github/scripts/test-validate-release-tag.sh` 新增 runner-label 守卫：
  断言 release/trial workflow 的 aarch64 使用 `macos-latest`、x64 使用
  `macos-15-intel`，且不再出现 `macos-14`；validator 现 PASS=11。
- `minimal/Cargo.toml` 与 `minimal/Cargo.lock`（`proxybot-min`）升为 **2.1.1**；
  `minimal/CHANGELOG.md` 新增 `[2.1.1] — 2026-12-26`（发布工程修复、功能同
  2.1.0），`[2.1.0]` 保留为 tag pushed/no Release/superseded 记录。
- 新增 `docs/status/2026-12-26-release-2.1.1.md` 作为当前恢复候选发布说明；
  旧 `docs/status/2026-12-26-release-2.1.0.md` 顶部标为历史失败记录；
  `docs/status/2026-12-25-release-2.0.1.md` 仍为未发布/被取代历史。
- 更新 `docs/status.md`（增加 2.1.0 tag 保留但无 Release 行）、`docs/roadmap.md`、
  `docs/release-checklist.md`、README/minimal README、中英文 index/getting-started、
  `docs/releasing.md`、`docs/gateway-beta.md`、`docs/legal/sing-box.md`、
  `minimal/THIRD_PARTY.md`；当前未发布前 latest published 仍为 2.0.0，目标 tag
  `minimal-v2.1.1`，最终 2.1.1 版本 commit CI 尚未运行。
- 维护者/监督对 2.1.0 的发布决定延续到 2.1.1 恢复候选：允许在如实披露限制
  的前提下发布，但 Gateway Beta、unsigned/unnotarized、root 隔离/Windows/
  Intel/phone 实机等未验证项继续保持 NOT passed / 未勾选，不构成签收或豁免。

**本地验证（macOS 27.3.1 arm64，uid 501 非 root）：**

| 检查 | 结果 |
| --- | --- |
| `cargo test --locked --offline` | 55/55 通过 |
| `cargo clippy --locked --offline --all-targets -- -D warnings` | 通过 |
| `node --test minimal/web/curl.test.mjs` | 12/12 通过 |
| `node minimal/web/tls-hints.test.cjs` | 5 通过 |
| `node minimal/web/ui-regression.test.cjs` | 3 通过 |
| `bash .github/scripts/test-validate-release-tag.sh` | PASS=11 |
| `CARGO_NET_OFFLINE=true ... sh minimal/package.sh` | 本地 2.1.1 包；`proxybot --version` = `proxybot 2.1.1` |
| `sh minimal/rc-smoke-test.sh` | 18/18 通过；本地包 SHA-256 `d9836bf7c7f695cdc3dd00cc4cac21de1ce0baafc4164c82355d5d96876bccd8`（非发布资产） |
| `mkdocs build --strict` / workflow YAML 解析 | 通过 |

**后续步骤（尚未执行）：**

1. 监督快审后 push 2.1.1 恢复 commit 到 `origin/main`，等待该精确 commit 的
   Minimal CLI CI macOS/Windows 全成功。
2. 在该 CI-tested commit 上 push annotated **`minimal-v2.1.1`**（不要触碰
   `minimal-v2.1.0` / `minimal-v2.0.0`），等待 tag-only release workflow
   validate/build（arm64 使用 macos-latest）/publish 全部成功。
3. 下载并核对所有 Release 资产 SHA-256，记录 tag/commit、run URL、资产哈希、
   Pages 结果；更新 docs/status、checklist、HANDOFF、Linear MIN-4/MIN-12。
   只勾实际完成项，root/实机/签名等未验证项保持未勾选并如实披露。

---

# 2.1.1 发布结果与证据交接（2026-12-26）

**状态：** **已发布**。当前最新 GitHub Release 为 **`ProxyBot CLI v2.1.1`**，
tag **`minimal-v2.1.1`**（annotated tag object
`11f20e0a3e3f3075d87e547ce17b2e450b8c5398`）指向
`5eba36e8d6875162e2dd4b2a7c78db3be9f474fe`（`5eba36e`），draft false、prerelease
false，published `2026-12-26T03:49:54Z`：
<https://github.com/mbpz/proxybot/releases/tag/minimal-v2.1.1>。

此前 `minimal-v2.1.0` tag 仍保留但无 GitHub Release（run `51887485377`：validate、
Windows x64、macOS x64 成功；arm64 `macos-14` 两次在分配 runner 前取消，publish
skipped），不得写成已发布；`minimal-v2.0.0` 未改动；从未发布的 `2.0.1` 候选保持
历史记录。

**发布验证事实：**

- Hosted Minimal CLI CI run `51889312128` completed success（macOS + Windows）；
  Pages run `51889312113` success。
- Tag release run `51890630390` completed success：validate success；Build
  Windows x64 成功；Build x64（`macos-15-intel`）成功；Build arm64
  （`macos-latest`）首次因 macOS 容量排队约 15 分钟后被 cancel，**同一 job
  rerun 后成功**；Publish CLI release success。
- 资产已下载到 `/private/tmp/proxybot-release-2.1.1`，全部 10 个资产的
  `.sha256` 与 GitHub API digest 均匹配：

| 资产 | bytes | SHA-256 |
| --- | ---: | --- |
| `proxybot-min-aarch64-apple-darwin.tar.gz` | 4391008 | `f572995e89eee658b672d50313e62625b4c73bf6663d503e563992725d1e352d` |
| `proxybot-min-x86_64-apple-darwin.tar.gz` | 4760872 | `972ca91eff2cb29adda1c148bdfd1f4e8f23da61024091123c36490e0d4f1053` |
| `proxybot-min-x86_64-pc-windows-msvc.zip` | 4218038 | `343133200ef801dcd31c0b1eb917ab4418e352f6921388bf1a51b08e39a37630` |
| `install.sh` | 4444 | `703f9505950b255f1e5b8eeab1cd18ad1b3d7fc28f380a1e6cc806f016627dc3` |
| `uninstall.sh` | 658 | `08d55626d98b89e0adf8de66eb257f6a763fa543fc4b04adb375d3549c281ecd` |

其余 5 个 `.sha256` sidecar 的自身 SHA-256 与 API digest 也匹配。Windows ZIP 的
`.sha256` 为 CRLF，Unix `shasum -c` 需先 `tr -d '\r'` 才能按文件名读取；轻微
非阻断平台格式注意事项，digest 已验证，不影响发布结论。

- 归档：macOS arm64/x64 tar 均含 `proxybot`、`LICENSE`、`THIRD_PARTY.md`、
  `uninstall.sh`，无 `sing-box`；Windows ZIP 含 `proxybot.exe`、`LICENSE`、
  `THIRD_PARTY.md`。`file` 确认为 Mach-O arm64 / x86_64 与 PE32+ x86-64。
- 下载的 arm64 包内 `proxybot --version` = `proxybot 2.1.1`；x64 通过 Rosetta
  `--version` 也为 `proxybot 2.1.1`。

**文档更新（最终证据 commit，仅文档，不改代码/版本/tag）：**

- `docs/status/2026-12-26-release-2.1.1.md` 改为已发布说明，加入 GitHub Release
  元数据、run URL/状态、资产表、归档/二进制检查、Windows `.sha256` CRLF 说明、
  2.1.0 保留失败记录及未验收限制；`docs/status.md`、`docs/roadmap.md`、
  `docs/release-checklist.md`、README/minimal README、中英文 index/getting-started、
  `docs/releasing.md`、`docs/gateway-beta.md`、`docs/legal/sing-box.md`、
  `minimal/THIRD_PARTY.md` 均更新为“当前已发布 2.1.1”，保留 2.1.0 tag 失败历史。
- Checklist 已勾选仅已获得的 hosted CI、tag/release workflow、Release 发布、
  10 资产下载与 `.sha256`/API digest 校验和发布文档项；root 隔离 macOS Gateway、
  Windows/Intel/物理手机实机、签名/公证等仍未勾选，不冒充通过。
- 本地发布前验证仍保留：cargo 55/55、clippy、Node cURL 12/12、TLS 5/5、
  UI 3/3、validator PASS=11、`mkdocs --strict`、本地 2.1.1 包/18 smoke、
  `proxybot --version 2.1.1`。本地包 SHA-256
  `d9836bf7c7f695cdc3dd00cc4cac21de1ce0baafc4164c82355d5d96876bccd8` 是发布前
  本地构建，不是发布资产。

**仍需完成（不因发布而签收）：**

- root 隔离 macOS Gateway validation（pf/TUN/forwarding、launchd lifecycle、
  recovery failure/retry）仍待执行；命令见
  `docs/status/2026-12-25-min3-gateway-recovery.md`。
- 2.1.1 实机验收：macOS ARM64 clean/upgrade、macOS Intel、Windows x64
  proxy/CA/HTTPS/firewall/uninstall、物理手机；2.0.0 device-validation 仅历史
  PARTIAL，不代表 2.1.1。
- macOS 签名/公证与干净外部 Mac Gatekeeper、Windows Authenticode 仍待完成；
  published 2.0.0/2.1.1 macOS 资产 unsigned/unnotarized。
- Linear MIN-4/MIN-12 仍需按监督授权更新最终发布证据，并明确保留未验收项；
  不得把 root/实机/签名写成通过。

---

# GitHub hosted root Gateway validation（2026-12-26）

**结果：** `workflow_dispatch` run **`51898438567`** completed/success，head
`88ed0adb18adb4c9b45419fd8f6956ff43767be9`（工作流树等同 `efadbf5`+main docs），
artifact **`gateway-root-validation-51898438567-1`** 已下载并核对于
`/private/tmp/gateway-root-validation-88ed`。

- 环境是 GitHub-hosted **ephemeral macOS 26.7.3 ARM64 VM**
  (`RELEASE_ARM64_VMAPPLE`, build 25G342)，不是物理 Mac；`sudo -n` 后 uid 0。
  ProxyBot 2.1.1；测试用 sing-box v1.14.4 revision `c005f353...`，Go 1.26.10，
  tags `with_gvisor,with_quic`。
- `CAPABILITY_RESULT: PASS`（root/sudo、pf query/anchor、launchd system、
  default route、tun-probe 创建 utun、sing-box version、ProxyBot API、初始
  forwarding=0、utun6 初始不存在）。
- Section A `minimal/gateway-launchd-test.sh`：`TEST COMPLETE PASS=22 FAIL=0`
  （真实 TUN/pf/forwarding/launchd 生命周期、stop/crash/no-auto-restart/
  uninstall/internet）。
- Section B：先验证/归档/删除停止的 owned state；注入
  `PROXYBOT_RECOVERY_FAIL=1` start 后 running、utun6/forwarding=1/anchor rules；
  首次 stop 非零1且保留 `recovery_failed`+injected error+retry hint，
  supervisor/sing-box 消失；重试 stop 0→`stopped`/errors empty；anchors 空、
  utun6 无、forwarding0、Mac HTTPS200；重复 stop 幂等。
- Section C：kill -9 supervisor 确认消失/留下 stale running；注入
  `uninstall-service` 非零1但移除 plist/unload job并保留 `recovery_failed`；
  重试 uninstall 0；anchors 空、utun6 无、forwarding0、Mac HTTPS200。
- 总计 `PASS=54 FAIL=0` / `VALIDATION_RESULT: PASS`；最终 artifact state
  `stopped`/recovery success/errors[]，cleanup 记录 forwarding `0 -> 0`。
- **首次 harness 失败历史：** run `51897575052` 的 Section B 因 Section A 遗留
  owned stopped state 被注入 env 的旧状态清理提前消费而失败；这是测试编排问题，
  不是产品/Gateway 失败；`88ed0ad` 增加验证 idle/无残留 PID 后归档清理，重跑
  `51898438567` 全通过。
- **覆盖边界：** 上述是 ephemeral VM 的 non-interactive root subset，不是物理
  Mac/手机验收，也不使 Gateway Beta 晋级；交互 sleep/wake、Wi-Fi/CIDR 切换、
  真实手机浏览仍需手工隔离 root host。Checklist 只勾选匹配 automate 证据的
  root 项，其余保持未勾选；本批仅文档更新，无代码/workflow/tag 变化。

---

# 2.1.1 证据同步与口径收口（2026-12-26，仅文档）

本段收口此前散落的 2.1.1 验收口径，替代上文较早的“待做”描述：

- **隔离本机 0.1.13→2.1.1 升级**（commit `3945cb9`，
  `docs/status/2026-12-26-upgrade-0.1.13-to-2.1.1.md`）：macOS 27.3.1 arm64
  Apple M4，uid 501 非 root，临时 HOME/prefix/data-dir 与临时 CA；发布资产校验，
  升级 **PASS=100/0**，fresh 2.1.1+purge **PASS=32/0**。旧历史/规则/passthrough
  与 CA key+PEM/指纹/600 权限保留；新 HTTP/HTTPS、HAR、SQLite integrity、
  uninstall 数据保留均通过。仍是**隔离本机**，不是独立外部干净 Mac，也不是
  macOS 系统钥匙串/System trust CA 安装删除。
- **真实 Xiaomi Mi 10（Android 13，non-emulator）显式代理**
  （`docs/status/2026-12-26-physical-android-phone-validation.md`）：同 LAN、
  ProxyBot 2.1.1；Chrome + Android 用户 CA 完成 HTTP/HTTPS MITM/响应解密；
  MIUI 内置浏览器 HTTP 成功但 HTTPS 拒绝用户 CA，限制保留。该证据是
  **explicit LAN proxy only**，不是 Gateway TUN/pf/手机路由路径，也不是
  macOS 系统信任。
- **GitHub-hosted ephemeral macOS 26.7.3 ARM64 VM root Gateway**
  （run `51898438567`，artifact `gateway-root-validation-51898438567-1`）：
  capability PASS；`gateway-launchd-test.sh` PASS=22 FAIL=0；恢复失败首次 stop
  非零→retry→stopped/errors empty；crash-after-uninstall 注入失败→retry；
  总 **PASS=54/0**；不是物理 Mac，交互 sleep/wake、Wi-Fi/CIDR、真实手机 Gateway
  未覆盖；首次 run `51897575052` 为测试编排 stale-state 修正历史，非产品失败。
- **MIN-9（Windows x64 物理设备）与 MIN-10（macOS Intel 实机）**：用户确认
  硬件不可提供，已 **Canceled**（非产品失败；不是通过，也不再列为 pending/
  In Progress）。当前文档中所有引用同步为 Canceled。
- **MIN-11 本身未在本 commit 中改终态**；仍由监督依据独立审计决定。当前明确
  保留的未验证项：独立外部干净 Mac、macOS 系统钥匙串/System trust CA 安装删除、
  交互 sleep/wake/Wi-Fi/CIDR/真实手机 Gateway 路由、真实微信/银行/固定证书应用。

---

# MIN-11 外部干净 ARM64 VM 与 macOS 系统信任验收完成（2026-12-26）

本段替代上一段“MIN-11 终态未定”和“独立外部干净 Mac/系统钥匙串待验证”的
工作口径；上一段作为同步时点的历史记录保留。

- **成功证据**：GitHub-hosted ephemeral macOS 26.7.3 build 25G342 ARM64 VM，
  uid 501 `runner`，workflow run **`51904935024`**，head
  `c40bde238bb8b16f600446a483483546f5287e11`，completed/**success**；已下载
  审阅 artifact `m11-clean-host-validation-51904935024-1`，summary
  **PASS=87 FAIL=0**、`VALIDATION_RESULT: PASS`、`RESIDUAL_CHECK: PASS`。
  文档：`docs/status/2026-12-26-min11-clean-host-validation.md`。
- **覆盖**：从公开 GitHub Release 下载 2.1.1 arm64 tar/install/uninstall，
  `.sha256` 与 Release API digest 均匹配；临时 HOME/prefix/data 用发布
  `install.sh` 安装并确认 2.1.1；显式 HTTP/HTTPS、dashboard/API/CA 下载；
  SecureTransport `/usr/bin/curl` 信任前 rc60、System Keychain 加入本次唯一 CA
  后 post-trust 200 且 ProxyBot 解密入库；默认 uninstall 保留 history/rules/
  CA/key(mode600) 与已信任 CA；产品自身 `uninstall.sh --purge --yes` 删除
  binary/share/data、精确 CA 指纹与 admin trust，查询成功 count=0，叶子不再
  受信任；原有 5 张 System keychain 证书仍在，harness cleanup 未代删 CA/trust，
  仅上传脱敏日志。
- **历史运行不计为产品失败**：`51901243297` 排队时取消；`51901676304` 暴露
  harness trust 命令无界超时后取消；`51903360253` 因 GitHub 15 分钟无 macOS
  runner 被取消。`c40bde2` 加硬超时与阶段标记后同一 main 运行成功。
- **范围边界**：这是外部一次性 macOS ARM64 VM，不是物理 Mac；交互
  sleep/wake、Wi-Fi/CIDR、真实手机经 Gateway、物理 Mac Gateway 和物理外机
  Gatekeeper/签名仍未验证；MIN-9 Windows x64 物理与 MIN-10 macOS Intel 实机
  因硬件不可用 Canceled，未通过。不晋级 Gateway Beta。
- **Linear MIN-11**：上述证据关闭发布干净主机安装与 macOS System-keychain
  信任缺口，结合 `3945cb9` 升级 100/100 + fresh 32/32、`b482625` 真实 Mi 10、
  `a690350` root Gateway 54/0 及文档同步，MIN-11 标记 **Done**；设计限制保留。
