# FULLTEST-T10 / MIN-81 平台与浏览器/客户端覆盖矩阵

> 本文件由 `scripts/t10_platform_matrix.py render` 从 `docs/status/evidence/t10/platform-coverage-matrix.json` 生成；请修改账本后重跑 `render --write` 与 `check`，不要手工改表。

- **Issue：** [MIN-81](https://linear.app/mini4ai/issue/MIN-81)
- **审计日期：** 2026-12-31
- **审计基线：** `origin/main@954b49d`（`954b49dfbfd88ddb4ad2169730de4a955754d998`）；抓取于 2026-12-31（git fetch origin 后）
- **T01 最终验收基线：** `main@7e74494`（`7e74494d8de6d96845b159913a8520c9f4c80861`，MIN-72 Done 记录）
- **最终候选（FINAL_COMMIT/tag）：** 尚未冻结：T01 最终验收基线为 main@7e74494；当前审计基线 main@954b49d；发布工件绑定 minimal-v2.2.0@97a14c9、desktop-v0.0.1-preview.5@acb8f2b、desktop-v0.0.2-preview.1@3cb4e40。冻结最终 tag/commit 时受影响行须用该 FINAL_COMMIT 的 CI 工件重跑并回填，不能沿用旧 commit 的 PASS。
- **当前建议 MIN-81 状态：** Backlog（保留；本矩阵为账本，非 PASS 签收；待依赖项补最终证据并按本文件回填）

## 最终 commit / 工件口径

本矩阵不伪造单一 FINAL_COMMIT/tag。每行记录该证据实际绑定的 commit/工件与验收基线：T01 Done 绑定 main@7e74494d8de6d96845b159913a8520c9f4c80861（CI run 52901535288/52901535291/52901535199）；审计时 origin/main=954b49dfbfd88ddb4ad2169730de4a955754d998，其 Minimal CLI CI 52927268565、Pages 52927268623、Minimal trial 52927942138、Desktop trial 52929467440 均 success，Desktop release contract 最近在 aede31f（52924989207）success。旧提交/旧工件（Preview.5 acb8f2b、acb8f2b Lite trial、5dc8389 root CI 等）只证明其自身工件范围；最终候选冻结后必须重新绑定并复验。历史 Mi 10（Android 13，serial 3bba8ff1）证据只作历史来源，当前 Android 行以用户 2026-12-31 指定的 Xiaomi 9（cepheus，Android 11，serial f1a524f0）为准。

## 状态图例

| 状态 | 含义 |
| --- | --- |
| `PASS` | 已执行且有证据（仅限该行工件/环境/范围） |
| `FAIL` | 已执行但失败；保留失败证据，修复后须复跑 |
| `BLOCKED` | 外部前置/产品缺口/环境阻塞，未通过 |
| `NOT_APPLICABLE` | 不在产品支持/承诺范围内（不是通过） |
| `CANCELED` | 用户因硬件不可用取消（不是通过，不再待办） |
| `UNEXECUTED` | 未执行（无设备/无负载窗口/无测试入口等） |

## 状态分布

| 总格数 | `PASS` | `FAIL` | `BLOCKED` | `NOT_APPLICABLE` | `CANCELED` | `UNEXECUTED` |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 50 | 23 | 3 | 6 | 4 | 3 | 11 |

> 状态分布由账本计算；PASS 仅覆盖该行写明的工件/环境/产品面，不代表其他平台或最终候选。

## 阅读方式与证据分层

- 每格必须同时读：产品面/客户端、状态、最终 commit/工件、OS/版本/架构与环境、对应 issue、证据路径/URL、限制/依赖。PASS 仅表示该行写明范围内的执行通过，不是全局/其他平台通过。
- 物理机、CI/VM、headless、静态资产严格分层：Hosted CI（GitHub-hosted macOS/Windows/Ubuntu VM）与本地物理 Mac、Xiaomi 9 物理机是不同证据层；headless/AX/offline 解包不能冒充物理 GUI/真实手机。
- Android 当前目标为 Xiaomi 9（cepheus，serial f1a524f0，Android 11，MIUI）；历史 Mi 10（Android 13，serial 3bba8ff1）仅作历史基线单列，不能关闭当前行。iOS、macOS Intel、Windows 物理、其他 Android OEM 当前无可用设备的行如实记 BLOCKED/UNEXECUTED/CANCELED，不得缩小承诺或伪造结果。
- MIUI 内置浏览器拒绝用户 CA（已知兼容性限制）；Chrome 类支持用户 CA 且非 pinning 客户端单列。pinned/不信任用户 CA App 按设计不承诺明文解密（M1 下只保留 L3/L4 元数据；不 root/ADB/系统 CA/绕过 TLS 警告）。
- 非 PASS 行保留原因；FAIL 保留失败证据，修复后须以新 CI 工件复跑才能转 PASS；未跑项不得写 PASS。证据路径全部为仓库内路径或 https URL；/private/tmp 会话目录仅在限制中作补充，不计仓库证据。

## 一、macOS arm64 物理机（当前主机 Mac16,10 / Apple M4 10 核 / 16 GiB / macOS 27.3.1 26C91 arm64）

当前主机为物理 Mac，不是 CI VM。T02/T08/T11/T13 的真实二进制 gate 与 CI 工件只读运行在物理 Mac 上；Gateway root CI 行则明确是 GitHub-hosted ephemeral VM，不能冒充物理 Mac。

| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `mac-arm64-desktop-t02` | Desktop Rune — Traffic / Devices / Gateway / Setup / Guide（自动化与真实二进制 gates） | **PASS** | 验收基线 main@7e74494；Preview.5 工件 desktop-v0.0.1-preview.5 @ acb8f2b（GUI 2924872b…，sidecar 0de9c3fa…）；min53/min55/min65 只读模式 + 7 个 shell gates | macOS 27.3.1 arm64 物理机（Mac16,10，Apple M4，16 GiB）；真实 GUI/headless 运行 CI 工件（非 CI VM） | MIN-73 / T02（Done） | [status/2026-12-31-t02-readonly-gates.md](2026-12-31-t02-readonly-gates.md)；[status/2026-12-31-t02-d5-stability-fix.md](2026-12-31-t02-d5-stability-fix.md)；[CI run 52901535291](https://github.com/mbpz/proxybot/actions/runs/52901535291) | gate 使用临时 profile/随机端口；root/TUN/pf/SingBox 真实后端与物理手机不在 T02 范围（见 MIN-77/78/86）；T13 人工键盘/IME/读屏另计；验收基线为 7e74494，而非 954b49d。 |
| `mac-arm64-desktop-t08` | Desktop Rune — unsigned arm64 Preview 打包 / 安装 / 启动 / 升级 / 卸载 | **PASS** | desktop-v0.0.2-preview.1 @ 3cb4e40（tar f41eacd3…，manifest 437/437，GUI 0.0.2 ad-hoc）；上一版 Preview.5 @ acb8f2b | macOS 27.3.1 arm64 物理机（LaunchServices 正常窗口自动退出、隔离 HOME/applications/profile；非外部干净 Mac） | MIN-79 / T08（Done） | [status/2026-12-31-min79-preview002-publish-upgrade.md](2026-12-31-min79-preview002-publish-upgrade.md)；[status/2026-12-31-t08-preview5-recheck.md](2026-12-31-t08-preview5-recheck.md)；[Release desktop-v0.0.2-preview.1](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.1)；[CI run 52921276279](https://github.com/mbpz/proxybot/actions/runs/52921276279) | unsigned community Preview（ad-hoc，无 Developer ID/公证/Gatekeeper 认证）；不覆盖 clean external Mac、真实窗口像素截图（TCC）、Windows runtime；跨版本仅 0.0.1→0.0.2 已测。 |
| `mac-arm64-desktop-t11-perf` | Desktop Rune — release 性能预算（setup / first poll / input→frame p95·max / frame / scroll / idle RSS·CPU / binary size / cleanup） | **PASS** | CI-only Desktop trial GUI main@80426e7（GUI 26851d78…，run 52916815283）；新 main 954b49d 已有 trial 工件（run 52929467440）但尚未回填性能复验 | macOS 27.3.1 arm64 物理机（quiet/隔离 profile/随机 loopback 端口），测试 CI 工件 | MIN-82 / T11（In Progress；本格为已测预算子集） | [status/2026-12-31-min82-final-main-scale-soak.md](2026-12-31-min82-final-main-scale-soak.md)；[CI run 52916815283](https://github.com/mbpz/proxybot/actions/runs/52916815283)；[CI run 52929467440](https://github.com/mbpz/proxybot/actions/runs/52929467440) | 预算与脚本未放宽；历史：Preview.5 FAIL（input p95 18.699/18.362ms）、7e74494 2/2 PASS、5dc8389 2/4 FAIL（既有尾延迟 scripted_over_budget_frames=1）；80426e7（含 #63 渐进 reveal）4/4 PASS、每轮 scripted_over_budget_frames=0/180。T11 仍 In Progress，小时级/高负载 soak 未执行；当前审计基线 954b49d 的性能结论待回填。 |
| `mac-arm64-desktop-t11-scale` | Desktop Rune — 100k SQLite history、连续真实 proxy 事件与有界窗口/缓存 | **PASS** | CI-only Desktop trial GUI main@80426e7（GUI 26851d78…，run 52916815283）；证据 docs/status/evidence/min82/2026-12-31-final-main-80426e7/ | macOS 27.3.1 arm64 物理机；headless + 真实窗口；临时 profile | MIN-82 / T11（In Progress） | [status/2026-12-31-min82-final-main-scale-soak.md](2026-12-31-min82-final-main-scale-soak.md)；[status/evidence/min82/2026-12-31-final-main-80426e7/traffic-bench.json](evidence/min82/2026-12-31-final-main-80426e7/traffic-bench.json)；[status/evidence/min82/2026-12-31-final-main-80426e7/traffic-bench.txt](evidence/min82/2026-12-31-final-main-80426e7/traffic-bench.txt)；[CI run 52916815283](https://github.com/mbpz/proxybot/actions/runs/52916815283) | 100k headless 4.23s/RSS 147 MB；40 连续真实请求 40 received/37 inserted/3 dup/0 overflow；不替代小时级 soak 或并发 HTTPS/WSS 联合矩阵。 |
| `mac-arm64-desktop-t11-soak` | Desktop Rune — 小时级/高负载连续真实 proxy/capture + 周期启停资源采样与联合并发（HTTPS/WSS/TLS/多 capture/Gateway） | **UNEXECUTED** | 待最终候选 CI 工件 | macOS arm64 物理机（需专用负载窗口；本轮未执行） | MIN-82 / T11（In Progress） | [CI run 52916815283](https://github.com/mbpz/proxybot/actions/runs/52916815283)；[Linear MIN-82](https://linear.app/mini4ai/issue/MIN-82) | 短/中等 soak 与有界 100k 测试不能冒充小时级或高负载长稳；真实 capture 与 Gateway/WireGuard 联合运行亦未执行。 |
| `mac-arm64-desktop-t13-auto` | Desktop Rune — 错误态/恢复/窄窗/doctor 滚动/模态边界/文档一致性（自动化与真实二进制几何） | **PASS** | 验收基线 main@7e74494；Preview.5 工件 @ acb8f2b；缺陷 MIN-88/89/90/91 已修复并 Done；MIN-70/91 文档一致性已修复 | macOS 27.3.1 arm64 物理机；T02 gates（min69 等）+ debug 回归；非人工键盘/读屏 | MIN-84 / T13（In Progress；本格为自动化子集） | [status/2026-12-31-min70-doc-consistency.md](2026-12-31-min70-doc-consistency.md)；[CI run 52901535291](https://github.com/mbpz/proxybot/actions/runs/52901535291)；[Linear MIN-84](https://linear.app/mini4ai/issue/MIN-84) | T13 仍 In Progress：人工物理键盘焦点、中文 IME、VoiceOver/读屏未执行；release 二进制几何证据来自 Preview.5/7e74494，不写人工无障碍 PASS。 |
| `mac-arm64-desktop-t13-manual` | Desktop Rune — 人工物理键盘/焦点/中文 IME/读屏与最终人工文档全矩阵复验 | **UNEXECUTED** | 待最终候选 CI 工件 | macOS arm64 物理机 + 人工输入/读屏；本轮未执行 | MIN-84 / T13（In Progress） | [Linear MIN-84](https://linear.app/mini4ai/issue/MIN-84) | headless/AX tree 不能替代真实 OS 输入、IME 与读屏；T13 依赖 MIN-84 最终人工证据。 |
| `mac-arm64-lite-t03` | Lite CLI/Web — 功能回归、显式 HTTP/HTTPS、Web API/UI、rules/HAR、gateway doctor 投影、CI 工件 smoke | **PASS** | acb8f2b Minimal CI trial 三平台工件（arm64/x64/Win x64）；7e74494/80426e7/954b49d trial 持续成功（954b49d Minimal CI run 52927268565、trial run 52927942138） | macOS 27.3.1 arm64 物理机运行 CI archive + GitHub-hosted macOS/Windows CI | MIN-74 / T03（Done） | [CI run 52531408652](https://github.com/mbpz/proxybot/actions/runs/52531408652)；[CI run 52530909928](https://github.com/mbpz/proxybot/actions/runs/52530909928)；[CI run 52927268565](https://github.com/mbpz/proxybot/actions/runs/52927268565)；[CI run 52927942138](https://github.com/mbpz/proxybot/actions/runs/52927942138) | minimal 全量 cargo fmt 已知历史漂移 4 个文件 exit 1（未声称 fmt 全绿）；真实 root/SingBox 数据面与手机真机不在 T03；Windows/Intel 物理另计。 |
| `mac-arm64-lite-t09` | Lite 2.2.0 — 已发布多平台资产校验与 macOS arm64 安装/升级/卸载/保留语义 | **PASS** | minimal-v2.2.0 @ 97a14c9（arm64 tar 7629fd2b…；x64 tar 435eb8…；Win x64 ZIP 35515094…） | macOS 27.3.1 arm64 物理机 + 隔离临时 HOME/prefix/data-dir；下载 live Release 资产 | MIN-80 / T09（Done） | [Release minimal-v2.2.0](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.2.0)；[status/2026-12-27-minimal-2.2.0-release-prep.md](2026-12-27-minimal-2.2.0-release-prep.md) | 仅已发布 2.2.0 资产；升级路径 0.1.13→2.2.0 与 2.1.1→2.2.0 已 PASS；Intel/Windows 物理硬件取消，仅资产/结构/CI 校验；unsigned 无 Authenticode/Developer ID。 |
| `mac-arm64-lite-t11-r10b` | Lite — r10b 短/中等 soak（16 轮 detached daemon / 12 轮 TLS MITM / 3 轮 slow-sink）与资源采样 | **PASS** | main@80426e7 Minimal CI arm64 trial（artifact 18310516067，archive 48c3cf16…，binary 179d5183…）；run 52916865644 | macOS 27.3.1 arm64 物理机；CI 工件只读 | MIN-82 / T11（In Progress） | [status/2026-12-31-min82-final-main-scale-soak.md](2026-12-31-min82-final-main-scale-soak.md)；[status/evidence/min82/2026-12-31-final-main-80426e7/r10b-soak.txt](evidence/min82/2026-12-31-final-main-80426e7/r10b-soak.txt)；[CI run 52916865644](https://github.com/mbpz/proxybot/actions/runs/52916865644) | 仅短/中等 soak（约 52s），不是小时级生产长稳；1800 轮长稳另见下一行。 |
| `mac-arm64-lite-t11-r10b-long` | Lite — r10b 1800 轮长稳（WireGuard 握手速率窗口） | **FAIL** | 修复前 CI 工件 1800 轮运行失败；修复 14ff55e（PR #73，合并 main@954b49d） | macOS arm64 物理机 + CI 工件；待修复后新 CI 工件重跑 | MIN-82 / T11（In Progress） | [status/2026-12-31-min82-wireguard-handshake-rate-limit-rca.md](2026-12-31-min82-wireguard-handshake-rate-limit-rca.md)；[PR #73](https://github.com/mbpz/proxybot/pull/73)；[CI run 52927942138](https://github.com/mbpz/proxybot/actions/runs/52927942138) | 根因：boringtun 外部 limiter 需调用方 reset_count()，Worker 未复位；修复已合入 954b49d（WireGuard runtime 20 passed/5 ignored，clippy 通过），但 1800+ 轮/小时级长稳必须用修复后 CI 重建的 Lite 工件重跑；当前不得标 PASS。 |
| `mac-arm64-gateway-root-ci` | Gateway Beta — 真实 root/TUN/pf/launchd/外部 sing-box 控制面与故障恢复（launchd start/stop/recovery/crash/retry/cleanup） | **PASS** | main@5dc8389 root Gateway 手工 CI run 52909794357（artifact id 18306439243，digest d17d9293…）；summary PASS=54 FAIL=0，manifest 37/37 | GitHub-hosted ephemeral macOS arm64 VM（CI，非物理 Mac）；root | MIN-78 / T07（Todo；本格为 CI VM root 子集） | [CI run 52909794357](https://github.com/mbpz/proxybot/actions/runs/52909794357)；[status.md](../status.md)；[gateway-release-acceptance-matrix.md](../gateway-release-acceptance-matrix.md) | CI VM 证据不等于物理 Mac；不覆盖 sleep/wake、Wi-Fi/CIDR 切换、物理 Xiaomi 9 透明数据面、真实 SingBox↔WireGuard 联调或高级 WireGuard 手机 VPN；T07 仍阻塞于物理/手机互通。 |
| `mac-arm64-gateway-wireguard-auto` | Gateway 高级 WireGuard — 自动化/loopback 真实握手 + 真实进程 start/stop/lease/profile 隔离（min53/min55） | **PASS** | 验收基线 7e74494；Preview.5 工件 @ acb8f2b 只读 min53/min55 PASS（manifest entries=38 等）；engine runtime 19/19 等测试 | macOS 27.3.1 arm64 物理机运行 CI 工件 + debug/unit 测试；非物理手机 | MIN-78 / T07（Todo；本格为自动/真实进程子集） | [status/2026-12-31-t02-readonly-gates.md](2026-12-31-t02-readonly-gates.md)；[status/2026-12-31-min86-wireguard-flow-collector.md](2026-12-31-min86-wireguard-flow-collector.md)；[CI run 52901535291](https://github.com/mbpz/proxybot/actions/runs/52901535291) | 高级 WireGuard 是显式 opt-in VPN，不是普通 Wi-Fi-only 路径；物理手机 WireGuard 互通未执行/无隔离设备；不覆盖 root/TUN/pf 普通 SingBox 数据面。 |
| `mac-arm64-gateway-physical` | Gateway Beta 普通 Wi-Fi-only SingBox/TUN/pf — 物理 Mac host root/admin 启停、pf 路由与旁路由数据面（配合 Xiaomi 9） | **FAIL** | main@954b49d；修复 PR #75（fix/min77-gateway-pf-identity @ 2433fc6，未合并）；现场证据见 MIN-77 评论与分支报告 | macOS 27.3.1 arm64 物理机（root/admin）+ Xiaomi 9 物理机（192.168.3.235 静态 IP）；物理链路 | MIN-77 / T06（Todo）+ MIN-78 / T07（Todo）+ MIN-86 / T15（In Progress） | [PR #75](https://github.com/mbpz/proxybot/pull/75)；[Linear MIN-77](https://linear.app/mini4ai/issue/MIN-77)；[Linear MIN-86](https://linear.app/mini4ai/issue/MIN-86) | 现场复现：gateway 报 running 但 pfctl -s info=Disabled，流量普通转发不进 TUN，DB 无 Gateway 记录；手动 root pfctl -E 后才产生 MITM 记录（带外，不算产品 PASS）；--client-ip 有效 token 仍被降级为 local_proxy/unknown；需合入 #75、CI 工件 root 复验 + M1 分层数据面 + T14 清理。 |
| `mac-arm64-preview-gatekeeper-external` | Desktop Preview — Gatekeeper 下载路径/干净外部 Mac 与签名公证声明 | **UNEXECUTED** | desktop-v0.0.2-preview.1（unsigned community，ad-hoc；ADR-0020 明确不做 Developer ID/公证/Gatekeeper 承诺） | macOS 27.3.1 arm64 物理机；真实下载路径/外部干净 Mac 未测试；本地 ad-hoc 签名已验证不代表 Apple 信任 | MIN-79 / T08（Done）+ MIN-81 / T10 | [status/2026-12-31-min79-preview002-publish-upgrade.md](2026-12-31-min79-preview002-publish-upgrade.md)；[adr/0020-open-source-community-and-gateway-beta.md](../adr/0020-open-source-community-and-gateway-beta.md) | 社区 unsigned Preview 按 ADR-0020 不承诺 Developer ID/公证/Gatekeeper；不得用 xattr/quarantine 绕过或关闭防护伪造通过；外部干净 Mac/Gatekeeper 真实下载路径未执行，不写 PASS。 |

## 二、macOS Intel（x86_64）

物理 Intel lane 已由用户于硬件不可用时取消（MIN-10，CANCELED），不得填通过。x64 发布资产可做静态/CI 校验；Desktop Preview 仅 macOS arm64。

| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `macos-intel-lite-asset` | Lite CLI x64 — 已发布 x86_64 资产结构与校验/托管 CI（无物理 Intel 运行） | **PASS** | minimal-v2.2.0 @ 97a14c9 x86_64-apple-darwin tar 435eb8…；GitHub Release digest/随包 .sha256 一致 | 静态资产校验 + GitHub-hosted macOS CI；非物理 Intel 机 | MIN-80 / T09（Done）+ MIN-74 / T03 工件范围 | [Release minimal-v2.2.0](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.2.0)；[status/2026-12-27-minimal-2.2.0-release-prep.md](2026-12-27-minimal-2.2.0-release-prep.md) | 只读资产/结构/CI 证据，不代表物理 Intel 安装/运行；物理 lane MIN-10 已 Canceled；不得写成物理 PASS。 |
| `macos-intel-lite-physical` | Lite CLI/Web — macOS Intel 物理机安装、显式 proxy、CA/HTTPS、卸载 | **CANCELED** | 无物理 Intel 工件；仅已发布 x64 资产可静态获取 | macOS x86_64 物理机 — 硬件不可用 | MIN-10（Canceled）+ MIN-80 / T09 + MIN-81 / T10 | [status.md](../status.md)；[getting-started.md](../getting-started.md) | 用户因硬件不可用取消（MIN-10）；非产品失败、非通过、不再待办；不伪造 Intel 物理结果。 |
| `macos-intel-desktop-x64` | Desktop Preview (Rune) — macOS x64 构建/运行 | **NOT_APPLICABLE** | desktop-v0.0.2-preview.1 仅 macOS arm64；contract 明确拒绝 x86_64 Mach-O | macOS x86_64（当前无支持工件） | MIN-79 / T08 + MIN-81 / T10 | [status/2026-12-31-min79-preview002-publish-upgrade.md](2026-12-31-min79-preview002-publish-upgrade.md)；[desktop-release-contract.md](../desktop-release-contract.md) | Preview 当前只发布/支持 macOS arm64；x64 非支持目标（发布合同断言 arm64 Mach-O 并拒绝 x86_64），不写通过。 |
| `macos-intel-gateway` | Gateway Beta（普通 SingBox/root/TUN/pf + 高级 WireGuard）— macOS Intel 物理机 | **CANCELED** | 无 Intel Gateway 物理证据（CI root 证据为 arm64 VM） | macOS x86_64 物理机；硬件不可用 | MIN-10（Canceled）+ MIN-78 / T07 + MIN-81 / T10 | [status.md](../status.md)；[gateway-release-acceptance-matrix.md](../gateway-release-acceptance-matrix.md) | 物理 Intel lane 已取消；无 Intel Gateway 证据；不能把 CI macOS arm64 或静态资产填 PASS。 |

## 三、Windows x64

Windows x64 发布 Lite CLI 资产且托管 CI 通过；但物理 Windows x64 lane 已由用户取消（MIN-9，CANCELED），CI/VM 不可当物理机。Desktop Rune Windows x64 仅 compile-only，无 runtime UI 支持。

| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `windows-lite-asset-ci` | Lite Windows x64 — 已发布 ZIP 结构/CI 测试、打包、Web UI/CA/HTTP smoke（非物理机） | **PASS** | minimal-v2.2.0 @ 97a14c9 ZIP（35515094…）；Minimal CI run 52531408652 Windows job success；954b49d Minimal CI 52927268565 success | GitHub-hosted Windows x64 CI VM + 静态资产校验；非物理 Windows | MIN-80 / T09（Done）+ MIN-74 / T03 + MIN-72 / T01 | [Release minimal-v2.2.0](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.2.0)；[CI run 52531408652](https://github.com/mbpz/proxybot/actions/runs/52531408652)；[CI run 52927268565](https://github.com/mbpz/proxybot/actions/runs/52927268565) | CI/资产结构通过不等于物理 Windows 运行；ZIP .sha256 文件 CRLF 导致 macOS shasum -c 文件名解析问题（十六进制哈希/manifest 一致）；Copy-as-cURL on Windows 隐藏未验证 PowerShell；无 Authenticode。 |
| `windows-lite-physical` | Lite Windows x64 — 真实物理机 CLI/显式 HTTP proxy/Web UI/rules/HAR/安装卸载 | **CANCELED** | 无物理 Windows 测试；仅已发布 ZIP 可下载 | Windows x64 物理机 — 硬件不可用 | MIN-9（Canceled）+ MIN-80 / T09 + MIN-81 / T10 | [status.md](../status.md)；[getting-started.md](../getting-started.md) | 用户因硬件不可用取消（MIN-9）；2.2.0 未在物理 Windows 测试；CI 不等于硬件验收。 |
| `windows-desktop-runtime` | Desktop Rune — Windows x64 runtime/UI | **NOT_APPLICABLE** | compile-only：release contract 断言/Windows compile boundary；无 Windows Preview 资产 | Windows x64 CI compile-only；非 runtime | MIN-79 / T08 + MIN-81 / T10 | [status/2026-12-31-min79-preview002-publish-upgrade.md](2026-12-31-min79-preview002-publish-upgrade.md)；[desktop-release-contract.md](../desktop-release-contract.md) | Windows x64 仅 compile-only boundary，无 runtime UI 支持；编译证据不填运行 PASS。 |
| `windows-gateway` | Gateway Beta — Windows x64 | **NOT_APPLICABLE** | 无 Windows Gateway 工件/支持声明 | Windows x64（非支持平台） | MIN-78 / T07 + MIN-81 / T10 | [gateway-beta.md](../gateway-beta.md)；[status.md](../status.md) | Gateway Beta 仅 macOS；Windows 不支持，不作为验收目标。 |

## 四、Xiaomi 9（cepheus / Android 11 / MIUI，serial f1a524f0，物理机）

用户 2026-12-31 指定 Xiaomi 9 替代历史 Mi 10（Android 13，serial 3bba8ff1）作为当前 Android 真机目标；历史 Mi 10 证据单列，不混同当前验收。主机 LAN 192.168.3.207，手机 192.168.3.235。

| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `xiaomi9-explicit-desktop` | 显式 HTTP proxy + 用户 CA — Desktop Rune Preview.5（Chrome HTTPS/WSS） | **PASS** | desktop-v0.0.1-preview.5 @ acb8f2b（GUI 2924872b…） | Xiaomi 9 cepheus Android 11 物理机（serial f1a524f0），Chrome；标准 Wi-Fi 手动代理+DHCP，用户 CA 由机主亲手 PIN 安装；物理机 | MIN-76 / T05（Done）+ MIN-68（In Progress） | [status/2026-12-31-min76-mi9-trusted-https-wss.md](2026-12-31-min76-mi9-trusted-https-wss.md) | 报告闭环普通显式代理；CA 安装由机主 PIN；最终清理由 MIN-85/T14；MIUI 内置浏览器不受信限制另列；不覆盖 Gateway/WireGuard/全流量。 |
| `xiaomi9-explicit-lite` | 显式 HTTP proxy + 用户 CA — Lite 2.2.0（Chrome HTTPS/WSS + 物理 QR 实扫 setup 页） | **PASS** | minimal-v2.2.0 @ 97a14c9 arm64 tar 7629fd2b…（proxybot 2.2.0） | Xiaomi 9 物理机；Chrome；标准 Wi-Fi 手动代理+DHCP；主屏幕二维码由用户系统相机实扫，MIUI 浏览器打开 ProxyBot device setup | MIN-68（In Progress）/ MIN-76 T05 Done + MIN-74 / T03 | [status/2026-12-31-min68-mi9-lite-trusted-https-wss.md](2026-12-31-min68-mi9-lite-trusted-https-wss.md) | 独立 Lite CA 与 Desktop CA 不同；物理 QR 实扫已做；MIUI 浏览器仅 HTTP setup 页，HTTPS 仍受用户 CA 限制；Gateway 行不由此关闭。 |
| `xiaomi9-chrome` | Chrome（Android）— 显式代理 HTTPS 解密 + WSS 双向帧（Desktop Preview.5 与 Lite 2.2.0） | **PASS** | Preview.5 @ acb8f2b / minimal-v2.2.0 @ 97a14c9 | Xiaomi 9 物理机 Chrome（后续记录 151）；物理机 | MIN-76 / T05 + MIN-68 | [status/2026-12-31-min76-mi9-trusted-https-wss.md](2026-12-31-min76-mi9-trusted-https-wss.md)；[status/2026-12-31-min68-mi9-lite-trusted-https-wss.md](2026-12-31-min68-mi9-lite-trusted-https-wss.md) | 仅 Chrome 类支持用户 CA 且非 pinning 客户端；不推广到所有 App/固定证书客户端；MIUI 浏览器拒绝用户 CA 另列。 |
| `xiaomi9-miui-http` | MIUI 内置浏览器 — 公开 CA/设备设置页面（HTTP，非 HTTPS 解密） | **PASS** | Lite 2.2.0 CA 页（物理 QR 实扫） | Xiaomi 9 物理机 MIUI 浏览器（系统相机扫码打开）；物理机 | MIN-68 | [status/2026-12-31-min68-mi9-lite-trusted-https-wss.md](2026-12-31-min68-mi9-lite-trusted-https-wss.md) | 仅证明 HTTP setup 页可达，不是 HTTPS 解密；MIUI 内置浏览器拒绝用户 CA，HTTPS 受信任证据不得写成 PASS。 |
| `xiaomi9-miui-https` | MIUI 内置浏览器 — 显式代理 HTTPS 用户 CA 解密 | **BLOCKED** | 无通过工件（历史 Mi 10 Android 13 实测为不受信告警） | Xiaomi 9 物理机 MIUI 浏览器；已知客户端限制；Mi9 未取得受信任 HTTPS | MIN-76 / T05 限制 + MIN-81 / T10 | [status/2026-12-31-min68-mi9-lite-trusted-https-wss.md](2026-12-31-min68-mi9-lite-trusted-https-wss.md)；[status/2026-12-26-physical-android-phone-validation.md](2026-12-26-physical-android-phone-validation.md) | MIUI 内置浏览器拒绝用户 CA（历史 Mi 10 Android 13 证据）；不用关闭 TLS 警告/root/系统 CA/绕过 pinning 解决；Chrome 行已单列 PASS。 |
| `xiaomi9-gateway` | Wi-Fi-only 透明 Gateway 旁路由 — 普通 SingBox/TUN/pf（IPv4 TCP 80/443 HTTP/HTTPS/WSS） | **FAIL** | main@954b49d + PR #75 @ 2433fc6（未合并）；Xiaomi 9 现场 run（Mac Gateway running/utun20/sing-box alive） | Xiaomi 9 物理机（静态 IP 192.168.3.235/24，Router=192.168.3.207，DNS=192.168.3.1，HTTP 代理=无，VPN=关）+ macOS arm64 物理 Mac root/admin；物理链路 | MIN-77 / T06（Todo）+ MIN-78 / T07（Todo）+ MIN-86 / T15（In Progress） | [Linear MIN-77](https://linear.app/mini4ai/issue/MIN-77)；[PR #75](https://github.com/mbpz/proxybot/pull/75)；[Linear MIN-86](https://linear.app/mini4ai/issue/MIN-86) | 实机发现两缺陷：PF 未启用却报 running（手动 pfctl -E 才捕获，带外不算产品 PASS）、--client-ip token 被降级 local_proxy/unknown；修复 PR #75 未合并/未用 CI 工件 root 复验；默认 unknown vs --devices inferred 分层未取得最终真机；全流量边界见 MIN-86。 |
| `xiaomi9-t15` | 全流量覆盖（M1 分层：L3/L4 元数据 + 条件 TLS/HTTP 明文）— Wi-Fi-only 旁路由逐类流量（TCP 非80/443、UDP/53、UDP/443、其他 UDP、ICMP、IPv6、pinned/未受信） | **BLOCKED** | main@954b49d；WP1 policy DTO（5dc8389）、WP2 flow schema（80426e7）、native WireGuard collector（79f260e）已合并；WP2a TUN collect kernel PR #74 @ a33c40e 未合并；BPF/sing-box collector/UI/IPv6/persistence 未接 | Xiaomi 9 物理机 + 物理 Mac root/admin；真机逐类矩阵未执行（产品未完成） | MIN-86 / T15（In Progress）+ MIN-77 / T06 + MIN-78 / T07 | [status/2026-12-31-min86-traffic-convergence.md](2026-12-31-min86-traffic-convergence.md)；[status/2026-12-31-min86-wireguard-flow-collector.md](2026-12-31-min86-wireguard-flow-collector.md)；[adr/0022-full-device-traffic-coverage-and-capture-layers.md](../adr/0022-full-device-traffic-coverage-and-capture-layers.md)；[PR #74](https://github.com/mbpz/proxybot/pull/74) | owner M1 已接受：范围内流量至少 L3/L4 元数据；pinned/E2E 仅元数据；WP2–WP5 真实采集/路由/IPv6 未实现/未真机；不得以窄范围 TCP 80/443 签收全流量；当前无 T15 PASS 证据。 |
| `xiaomi9-wireguard` | 高级 WireGuard VPN opt-in — Xiaomi 9 手机 WireGuard 客户端互通 | **UNEXECUTED** | 无（需单独 WireGuard 客户端/peer 导入/VPN 配置） | Xiaomi 9 物理机；未执行（且属于 advanced/developer 路径，不应用于普通显式路径） | MIN-78 / T07（Todo）+ MIN-86 / T15 | [Linear MIN-78](https://linear.app/mini4ai/issue/MIN-78)；[gateway-beta.md](../gateway-beta.md) | 普通用户 Wi-Fi-only 路径不采用 VPN；无隔离高级设备/未执行；不能冒充物理互通 PASS。 |
| `xiaomi9-t14` | 最终恢复/清理/签收（T14）— 手机 CA/代理/DHCP/下载物/宿主残留 | **BLOCKED** | Mi9 补充轮清理记录（代理=无/DHCP/WIFI VALIDATED/用户 CA=0）仅补充；最终门禁未执行 | Xiaomi 9 物理机 + macOS 宿主；需在所有物理/特权测试完成后由机主按标准 UI 复核 | MIN-85 / T14（Todo） | [Linear MIN-85](https://linear.app/mini4ai/issue/MIN-85)；[status/2026-12-31-min76-mi9-trusted-https-wss.md](2026-12-31-min76-mi9-trusted-https-wss.md) | T14 必须在 T05/T06/T07/T15 完成后执行；当前 T05 CA 留存供后续 Gateway，最终需删除 ProxyBot 用户 CA 与下载文件；不能以一次补充清理签收全项目；root pf anchors 仍需 root 复核。 |
| `xiaomi9-history-mi10` | 历史 Android 证据（Mi 10 Android 13 serial 3bba8ff1）— 显式代理 Chrome 用户 CA HTTPS（2.1.1） | **PASS** | minimal-v2.1.1（历史，非当前最终候选） | Xiaomi Mi 10 Android 13 物理机（历史设备，已被换出）；2.1.1 历史 | MIN-76 / T05 历史 + MIN-68 历史 | [status/2026-12-26-physical-android-phone-validation.md](2026-12-26-physical-android-phone-validation.md)；[status/2026-12-28-min68-physical-android-recheck.md](2026-12-28-min68-physical-android-recheck.md) | 仅历史对照：证明 2.1.1 曾用 Chrome 完成 HTTPS；不用于当前候选/当前 scope 签收；MIUI 内置浏览器拒绝用户 CA（历史）；用户 2026-12-31 指定 Xiaomi 9 替代 Mi 10。 |

## 五、iOS 物理设备（当前无设备）

当前无 iOS 设备，以下行全部 BLOCKED/UNEXECUTED，不伪造。iOS 标准 Wi‑Fi UI 的 Configure IP→Manual 实际提供 IP、Subnet Mask、Router、DNS 字段，可像 Xiaomi 一样用标准系统手动 IP 配置设置 Gateway（需记录/恢复 DHCP），因此不得以“iOS 标准 UI 没有 Router/Gateway 字段”写成 NOT_APPLICABLE；当前无设备仍是 BLOCKED/UNEXECUTED。

| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `ios-explicit-proxy` | iOS 物理设备 — 显式 HTTP proxy + 用户 CA（Safari/支持用户 CA 客户端 HTTPS） | **BLOCKED** | 无设备；未执行 | iOS 物理设备不可用（本轮无设备）；非模拟器 | MIN-81 / T10 + MIN-76 / T05 参考 | [Linear MIN-81](https://linear.app/mini4ai/issue/MIN-81)；[status/2026-12-31-min76-mi9-trusted-https-wss.md](2026-12-31-min76-mi9-trusted-https-wss.md) | 当前无 iOS 设备，BLOCKED/UNEXECUTED；标准操作：Wi‑Fi 手动 HTTP proxy（保持 IP/DNS 自动）、公开 CA 下载、设置→通用→VPN与设备管理安装描述文件、关于本机→证书信任设置完全信任 ProxyBot Local CA；不允许越狱/绕过。 |
| `ios-gateway` | iOS 物理设备 — 普通 Wi-Fi-only 透明 Gateway 旁路由（标准 Wi‑Fi 手动 IP 配置） | **BLOCKED** | 无设备 | iOS 物理设备不可用；未执行 | MIN-81 / T10 + MIN-77 / T06 + MIN-86 / T15 | [Linear MIN-81](https://linear.app/mini4ai/issue/MIN-81)；[Linear MIN-77](https://linear.app/mini4ai/issue/MIN-77) | 无设备 BLOCKED/UNEXECUTED；如未来有设备，标准 Wi‑Fi UI 可手动 IP/Router/DNS 并须记录/恢复 DHCP，不得以 UI 字段缺失判 NOT_APPLICABLE；Gateway 产品前置见 MIN-77/86。 |
| `ios-safari` | iOS Safari — 公开 CA 下载/HTTPS 解密（显式代理） | **UNEXECUTED** | 无；未执行 | iOS 物理设备不可用 | MIN-81 / T10 | [Linear MIN-81](https://linear.app/mini4ai/issue/MIN-81) | 无设备未执行；不得把 Android Chrome 成功泛化到 iOS Safari；需描述文件安装+“关于本机→证书信任设置”完全信任（不越狱、不绕过）。 |
| `ios-wireguard` | iOS — 高级 WireGuard VPN 客户端互通 | **UNEXECUTED** | 无 | iOS 物理设备不可用；无 WireGuard 客户端 | MIN-78 / T07 + MIN-81 / T10 | [Linear MIN-81](https://linear.app/mini4ai/issue/MIN-81)；[Linear MIN-78](https://linear.app/mini4ai/issue/MIN-78) | 无设备、无高级 VPN 客户端；不冒充互通。 |

## 六、其他 Android OEM / 版本与客户端限制

无真实设备/安装包的其他 Android OEM、版本与客户端行保持 UNEXECUTED；不预判 OEM 标准 Wi‑Fi UI 能力（支持标准静态 IP/网关则按 T06 边界评估，不支持才写该平台事实与原因）。

| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `other-android-explicit` | 其他 Android OEM/版本 — 显式 HTTP proxy + 用户 CA | **UNEXECUTED** | 无设备/无安装包 | 其他 Android 物理设备不可用；未执行 | MIN-81 / T10 | [Linear MIN-81](https://linear.app/mini4ai/issue/MIN-81)；[status/2026-12-26-physical-android-phone-validation.md](2026-12-26-physical-android-phone-validation.md) | 无真实设备/安装包，UNEXECUTED；Android 7+ 应用可选择不信任用户 CA；仅 Xiaomi 9 行有当前证据，不泛化。 |
| `other-android-gateway` | 其他 Android OEM — Wi-Fi-only Gateway（标准 Wi‑Fi UI 静态 IP/网关能力） | **UNEXECUTED** | 无设备 | 其他 Android 物理设备不可用；未执行 | MIN-81 / T10 + MIN-77 / T06 | [Linear MIN-81](https://linear.app/mini4ai/issue/MIN-81)；[Linear MIN-77](https://linear.app/mini4ai/issue/MIN-77) | 若 OEM 标准 Wi‑Fi UI 支持静态 IP/网关则可按 T06 边界评估；不支持标准 UI 设置 Router/Gateway 才记该平台 BLOCKED/NOT_APPLICABLE 并写原因；当前无设备 UNEXECUTED，不预先断言。 |
| `android-pinned` | Android 7+ 不信任用户 CA / certificate-pinned App — 应用层明文解密 | **NOT_APPLICABLE** | 不适用（按设计不支持） | 任意 Android 物理设备（客户端级限制） | MIN-81 / T10 + MIN-86 / T15（M1） | [adr/0022-full-device-traffic-coverage-and-capture-layers.md](../adr/0022-full-device-traffic-coverage-and-capture-layers.md)；[Linear MIN-86](https://linear.app/mini4ai/issue/MIN-86) | pinned/不信任用户 CA 客户端拒绝 MITM 或走 passthrough 是已知客户端限制；不关闭 TLS 安全、不 root/ADB/系统 CA/改 App；M1 下只保留 L3/L4 元数据、不承诺应用层明文。 |

## 七、浏览器 / 客户端矩阵

Chrome（支持用户 CA）与 MIUI 内置浏览器分列；不得把浏览器成功泛化为所有 App/固定证书客户端。Safari/iOS、桌面浏览器、其他客户端无实测即 UNEXECUTED。

| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `browser-chrome-mi9` | Chrome（Xiaomi 9 Android 11）— 显式代理 HTTPS 解密 + WSS | **PASS** | Desktop Preview.5 @ acb8f2b / Lite 2.2.0 @ 97a14c9 | Xiaomi 9 物理机，标准 Wi‑Fi 手动代理 + DHCP，用户 CA；物理 | MIN-76 / T05 + MIN-68 | [status/2026-12-31-min76-mi9-trusted-https-wss.md](2026-12-31-min76-mi9-trusted-https-wss.md)；[status/2026-12-31-min68-mi9-lite-trusted-https-wss.md](2026-12-31-min68-mi9-lite-trusted-https-wss.md) | 单一 Xiaomi 9/Chrome 证据；不泛化为所有 App/固定证书客户端/其他 OEM 浏览器。 |
| `browser-miui-http-mi9` | MIUI 内置浏览器（Xiaomi 9）— 公开 CA/设备设置页面（HTTP） | **PASS** | Lite 2.2.0 CA 页（物理 QR 实扫） | Xiaomi 9 物理机 MIUI 浏览器；物理 | MIN-68 | [status/2026-12-31-min68-mi9-lite-trusted-https-wss.md](2026-12-31-min68-mi9-lite-trusted-https-wss.md) | HTTP only；不是 HTTPS 解密；MIUI 浏览器拒绝用户 CA 的 HTTPS 限制见下行。 |
| `browser-miui-https-mi9` | MIUI 内置浏览器（Xiaomi 9）— 显式代理 HTTPS 用户 CA 解密 | **BLOCKED** | 无通过工件（历史 Mi 10 为不受信告警） | Xiaomi 9 物理机 MIUI 浏览器；已知客户端限制 | MIN-76 / T05 限制 + MIN-81 / T10 | [status/2026-12-31-min68-mi9-lite-trusted-https-wss.md](2026-12-31-min68-mi9-lite-trusted-https-wss.md)；[status/2026-12-26-physical-android-phone-validation.md](2026-12-26-physical-android-phone-validation.md) | MIUI 内置浏览器拒绝用户 CA；不得绕过 TLS 警告/关闭安全功能；Chrome 行单列 PASS。 |
| `browser-safari-ios` | Safari / iOS — 显式代理 HTTPS 解密 | **UNEXECUTED** | 无；未执行 | iOS 物理设备不可用 | MIN-81 / T10 | [Linear MIN-81](https://linear.app/mini4ai/issue/MIN-81) | 无设备；不把 Android Chrome 泛化到 iOS Safari；需描述文件+证书完全信任操作（不越狱/不绕过）。 |
| `browser-desktop` | 桌面浏览器（macOS/Windows Chrome/Safari/Firefox/Edge）— 访问 Lite Web UI/CA 页或作为显式代理客户端 | **UNEXECUTED** | 未测试（T03 使用 curl/Node/Web API、T13 使用 headless/Rune，不是桌面浏览器） | macOS/Windows 桌面浏览器未执行；物理机/VM 均未记录 | MIN-81 / T10 + MIN-74 / T03 + MIN-84 / T13 | [Linear MIN-81](https://linear.app/mini4ai/issue/MIN-81)；[status/2026-12-31-t02-readonly-gates.md](2026-12-31-t02-readonly-gates.md) | 无桌面浏览器实测；不得把 Node/curl 测试当浏览器兼容性 PASS；Web UI 可用但需单独浏览器证据。 |
| `browser-other-clients` | 其他客户端/App（Android/iOS 普通 App、系统工具、curl）— 用户 CA/HTTPS 捕获 | **UNEXECUTED** | 未逐一执行 | 未逐一执行；非当前真机目标 | MIN-81 / T10 | [status/2026-12-31-min76-mi9-trusted-https-wss.md](2026-12-31-min76-mi9-trusted-https-wss.md)；[adr/0022-full-device-traffic-coverage-and-capture-layers.md](../adr/0022-full-device-traffic-coverage-and-capture-layers.md) | 仅 Chrome 类实测；curl --cacert 仅诊断、不算普通信任；MIUI/固定证书/不信任用户 CA 客户端限制已知；不泛化。 |

## 八、跨平台 / 共享层 / 发布门禁

这些行覆盖 repo-wide 构建/静态门禁、共享 Engine/Core 契约与安全/许可边界；层属于自动化/CI，不是物理设备覆盖。

| ID | 产品面 / 客户端 | 状态 | 最终 commit / 工件 | OS / 版本 / 架构 · 物理 vs CI/VM/headless | 对应 issue | 证据（仓库路径 / URL） | 限制 / 依赖 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `cross-t01` | 构建/静态门禁/release contract/托管 CI 绿（T01 最终验收基线） | **PASS** | main@7e74494（PR #50–#54 已合并）；Minimal CI run 52901535288 success，Desktop contract 52901535291 success，Pages 52901535199 success | macOS arm64 开发宿主 + GitHub-hosted macOS/Windows CI VM；非物理手机 | MIN-72 / T01（Done） | [CI run 52901535288](https://github.com/mbpz/proxybot/actions/runs/52901535288)；[CI run 52901535291](https://github.com/mbpz/proxybot/actions/runs/52901535291)；[CI run 52901535199](https://github.com/mbpz/proxybot/actions/runs/52901535199) | Minimal 全量 fmt 仍 exit 1（4 个既有漂移文件 28 处）已如实单列；Engine 6 个 ignored 为 r10/r10b 手动基准/soak，由 MIN-82 记录 UNEXECUTED_POLICY/范围缺口；最终候选 tag/commit 若变更需在 FINAL_COMMIT 重跑 T01。 |
| `cross-main-954b49d-ci` | 当前审计基线 main@954b49d 托管 CI 状态（最新代码核对） | **PASS** | main@954b49d；Minimal CLI CI 52927268565 success；Pages 52927268623 success；Minimal trial 52927942138 success；Desktop trial 52929467440 success；Desktop contract 最近 aede31f 52924989207 success | GitHub-hosted CI（macOS/Windows）+ macOS arm64 宿主；非物理手机 | MIN-72 / T01 增量 + MIN-81 / T10 审计基线 | [CI run 52927268565](https://github.com/mbpz/proxybot/actions/runs/52927268565)；[CI run 52927268623](https://github.com/mbpz/proxybot/actions/runs/52927268623)；[CI run 52927942138](https://github.com/mbpz/proxybot/actions/runs/52927942138)；[CI run 52929467440](https://github.com/mbpz/proxybot/actions/runs/52929467440)；[CI run 52924989207](https://github.com/mbpz/proxybot/actions/runs/52924989207) | 954b49d 仅触发 Minimal CI/trial 与 Pages（Desktop release contract 因 path filter 未在 954b49d 触发，最近在 aede31f）；T01 的 Done 绑定仍是 7e74494；最终候选如用 954b49d 或其后提交，需以 FINAL_COMMIT 重新跑 T01/release contract。 |
| `cross-t04` | Desktop/Lite 共享 Engine/Core 契约一致性（过滤/分页/SSE、身份、GatewaySnapshot、CA URL、错误、schema 兼容、profile 隔离） | **PASS** | 最终回归 main@7e74494（Engine lib 190 passed/6 ignored、集成全通过；desktop 79+8；minimal 45+8）；T04 Done 记录 | macOS arm64 物理机 + CI；自动测试/双端对拍；非物理设备 | MIN-75 / T04（Done） | [Linear MIN-75](https://linear.app/mini4ai/issue/MIN-75)；[status/2026-12-27-min46-proxybot-core-drift-audit.md](2026-12-27-min46-proxybot-core-drift-audit.md)；[CI run 52901535288](https://github.com/mbpz/proxybot/actions/runs/52901535288) | 自动化/契约范围，不替代 T06/T07 root/SingBox 真机、T10 各平台物理覆盖、T11 性能/T13 人工 a11y。 |
| `cross-t12` | 安全/隐私/脱敏/导出（HAR/cURL）/许可证回归（Desktop + Lite + Engine） | **PASS** | 验收基线 main@7e74494（含 PR #51 merge 6ed77ed4）；Preview.5 / Lite 2.2.0 侧车 / debug 全套复验 | macOS 27.3.1 arm64 物理机 + 隔离 profile/随机端口；CI sidecar；非手机/Gateway | MIN-83 / T12（Done） | [status/2026-12-31-t12-community-verifier-fix.md](2026-12-31-t12-community-verifier-fix.md)；[CI run 52901535288](https://github.com/mbpz/proxybot/actions/runs/52901535288) | 结论限定 macOS arm64 主机与 CI；不泛化为所有平台/浏览器；严格 --require-clear 仍 fail-closed（rune-a11y UNKNOWN 保留）；8 慢连接满额第 9 连接 fail-fast 经监督裁决为有界非阻塞、无需改动；未做手机/真实用户数据。 |

## 仍依赖 MIN-77 / 78 / 82 / 84 / 85 / 86 的格与自动同步

以下依赖来自账本 `dependencies`；每项列出受影响行、当前状态、待回填的最小证据与证据槽。依赖标记为 `open` 时，校验脚本禁止任何受影响行标为 PASS。

### MIN-77 / T06 小米9 Wi-Fi-only 透明 Gateway 旁路由

- **当前状态：** `open`（未完成，等待最终证据）
- **Issue：** [MIN-77](https://linear.app/mini4ai/issue/MIN-77)
- **受影响格：** `mac-arm64-gateway-physical`（当前 **FAIL**），`xiaomi9-gateway`（当前 **FAIL**），`xiaomi9-t15`（当前 **BLOCKED**）
- **需回填的最小最终证据：** 合并后的 PF 启用/状态 fail-closed + handoff 身份修复（PR #75）在 CI 工件上的 root/TUN/pf 复验；Xiaomi 9 标准 Wi‑Fi 静态 IP 配置下 Desktop/Lite IPv4 TCP 80/443 HTTP/HTTPS/WSS 真机记录（source_type=gateway、默认 unknown 与 --devices inferred 分层、停止/恢复与 DHCP 恢复）；同时满足 MIN-86 M1 边界与 T14 清理。
- **证据槽：** `docs/status/evidence/t10/dependencies/MIN-77.md`
- **建议：** 当前现场 FAIL（PF 未启用却报 running；handoff token 被降级）。PR #75 未合并，尚无最终 CI 工件复验；不得用带外 pfctl -E 或窄范围 TCP 80/443 结果签收。
- **最终证据：** 未提供

### MIN-78 / T07 Gateway 控制/策略/恢复与高级 WireGuard 功能矩阵

- **当前状态：** `open`（未完成，等待最终证据）
- **Issue：** [MIN-78](https://linear.app/mini4ai/issue/MIN-78)
- **受影响格：** `mac-arm64-gateway-physical`（当前 **FAIL**），`xiaomi9-gateway`（当前 **FAIL**），`xiaomi9-wireguard`（当前 **UNEXECUTED**），`xiaomi9-t15`（当前 **BLOCKED**）
- **需回填的最小最终证据：** 真实物理 Mac/root + Xiaomi 9 的普通 SingBox 数据面与控制/恢复复验；高级 WireGuard 物理互通（隔离 WireGuard 客户端/peer/VPN）与策略/计数/恢复证据；root CI VM 子集（run 52909794357，PASS=54）只作为 CI VM 层证据。
- **证据槽：** `docs/status/evidence/t10/dependencies/MIN-78.md`
- **建议：** root/tunnel/pf/launchd/外部 sing-box 控制与恢复已在 GitHub-hosted ephemeral macOS arm64 VM 通过；物理 Mac/手机透明数据面与高级 WireGuard 手机互通仍阻塞（Todo）。
- **最终证据：** 未提供

### MIN-82 / T11 性能、并发、长稳与资源上限

- **当前状态：** `open`（未完成，等待最终证据）
- **Issue：** [MIN-82](https://linear.app/mini4ai/issue/MIN-82)
- **受影响格：** `mac-arm64-desktop-t11-soak`（当前 **UNEXECUTED**），`mac-arm64-lite-t11-r10b-long`（当前 **FAIL**）
- **需回填的最小最终证据：** 修复 14ff55e 后用 CI 重建的 Lite 工件重跑 r10b 1800+ 轮长稳并回填资源/清理日志；小时级/高负载连续真实 proxy/capture + 周期启停采样；并发 HTTPS/WSS/TLS/多 capture 与真实 capture+Gateway/WireGuard 联合矩阵；最终候选 CI 工件上的 release-perf 复验。
- **证据槽：** `docs/status/evidence/t10/dependencies/MIN-82.md`
- **建议：** 预算（4/4 PASS）、100k/40 连续真实请求、r10b 短/中等 soak（4 passed/51.83s）已 PASS；1800 轮长稳修复前 FAIL，修复已合入 954b49d 但尚未用新 CI 工件复跑；小时级与联合矩阵 UNEXECUTED。
- **最终证据：** 未提供

### MIN-84 / T13 错误态、恢复、无障碍、窄窗与用户文档一致性

- **当前状态：** `open`（未完成，等待最终证据）
- **Issue：** [MIN-84](https://linear.app/mini4ai/issue/MIN-84)
- **受影响格：** `mac-arm64-desktop-t13-manual`（当前 **UNEXECUTED**）
- **需回填的最小最终证据：** 真实物理键盘 Tab/Shift+Tab/Return/Space/Esc、焦点、复制粘贴、中文 IME、VoiceOver/读屏人工记录（附最终 CI 工件）；最终候选上自动化错误态/恢复/窄窗/文档复验；人工文档全矩阵复核。
- **证据槽：** `docs/status/evidence/t10/dependencies/MIN-84.md`
- **建议：** MIN-88/89/90/91 已修复 Done，文档一致性（MIN-70/91）已修复；自动化/真实二进制几何 PASS。剩余人工物理输入/IME/读屏 UNEXECUTED，不能以 headless/AX 代替。
- **最终证据：** 未提供

### MIN-85 / T14 强制最终门禁—手机与宿主恢复、敏感临时数据清理、最终签收

- **当前状态：** `open`（未完成，等待最终证据）
- **Issue：** [MIN-85](https://linear.app/mini4ai/issue/MIN-85)
- **受影响格：** `xiaomi9-t14`（当前 **BLOCKED**）
- **需回填的最小最终证据：** 在所有物理/特权测试完成后，由机主按标准 UI 复核 Xiaomi 9 Wi‑Fi 恢复 DHCP/自动、代理=无、VPN=关、删除 ProxyBot 用户 CA 与手机下载物（保留无关 CA）；宿主停止全部测试进程、释放端口/lease、清理临时 profile/CA/DB/敏感证据、root 复核 pf anchors/forwarding；最终联网与恢复前后状态证据。
- **证据槽：** `docs/status/evidence/t10/dependencies/MIN-85.md`
- **建议：** T14 当前 Todo/阻塞；Mi9 一次补充轮清理记录（代理=无/DHCP/WIFI VALIDATED/用户 CA=0）不能替代在所有测试后的最终门禁。
- **最终证据：** 未提供

### MIN-86 / T15 全流量承诺差距—M1 分层覆盖裁决与旁路验收

- **当前状态：** `open`（未完成，等待最终证据）
- **Issue：** [MIN-86](https://linear.app/mini4ai/issue/MIN-86)
- **受影响格：** `mac-arm64-gateway-physical`（当前 **FAIL**），`xiaomi9-gateway`（当前 **FAIL**），`xiaomi9-t15`（当前 **BLOCKED**）
- **需回填的最小最终证据：** owner M1 已接受；需 WP2 外部 sing-box/TUN BPF/pcap collector 接线与隐私/持久化、WP3 IPv4 其他 TCP/UDP/非 TCP 路由+真实计数、WP4 DNS/QUIC、WP5 IPv6 数据面/无绕过、WP6 条件 TLS/HTTP 明文（仅 M1）、以及 Xiaomi 9 真机逐类矩阵与旁路证据；pinned/E2E 仅元数据不得冒充明文。
- **证据槽：** `docs/status/evidence/t10/dependencies/MIN-86.md`
- **建议：** 已合并 WP1 policy DTO（5dc8389）、WP2 flow schema（80426e7）、native WireGuard collector（79f260e）；WP2a TUN flow kernel PR #74（a33c40e）未合并；BPF/sing-box collector/UI/IPv6/persistence 未接，无 T15 PASS 证据。
- **最终证据：** 未提供

## 自动同步与签收操作

JSON 账本（docs/status/evidence/t10/platform-coverage-matrix.json）是唯一事实源；Markdown 文档由 `render --write` 生成。依赖项 `state` 为 `open` 时，校验脚本禁止任何受影响行标为 PASS；依赖项标为 `final` 时必须带 `finalCommit` 与非空 `finalEvidence`（仓库路径须存在或为 https URL），且受影响行不得再把它列为 blockingIssues。因此后续只需补最终证据并更新对应行/依赖项，再跑 render --write 与 check，无需重审整张矩阵。

```bash
python3 scripts/t10_platform_matrix.py render --write
python3 scripts/t10_platform_matrix.py check
python3 scripts/t10_platform_matrix.py self-test
```

1. 证据回填：依赖 issue 完成后，在其报告/Linear 结论中给出最终 commit、CI 工件 SHA、命令/退出码、脱敏证据路径（建议放入 docs/status/evidence/t10/dependencies/MIN-xx.md）及剩余限制。
2. 依赖项更新：把该 issue 在账本 dependencies 中改为 state=final，填 finalCommit 与 finalEvidence（仓库路径或 https URL）；不得填不存在的路径。
3. 受影响行更新：按 dependencies[].affects 定位行，更新 status/artifact/environment/evidence/limitations，并从未完成的 blockingIssues 中移除该 issue；仍受其他依赖或硬件阻塞的行保持 BLOCKED/UNEXECUTED 并写明原因。
4. 重新生成与校验：运行 render --write 与 check；check 会验证 schema、状态枚举、证据路径存在、PASS 行无 blockingIssues、final 依赖证据存在且无行仍阻塞、生成文档与账本同步。
5. 提交 PR：生成文档与账本在同一聚焦 commit；CI Pages 工作流的 check 失败会阻止文档发布；不改 Linear，由监督者复核后更新 issue 状态。

**CI 自动校验：** 新增 `T10 platform matrix ledger` 工作流在 pull_request / push main（路径 docs/status/2026-12-31-t10-platform-browser-coverage-matrix.md、docs/status/evidence/t10/**、scripts/t10_platform_matrix.py）运行 `check` 与 `self-test`；Deploy GitHub Pages 工作流也在 MkDocs 构建前运行 `check`（覆盖 docs/** 与 scripts/t10_platform_matrix.py 变更）。账本/文档不同步或证据失效时直接失败。

## 非声明 / 未覆盖边界

- 本矩阵不声称已完成全平台验收，不把 CI/VM/headless/静态资产当物理机，不把未跑项写 PASS，不缩小或取消原承诺（iOS/Windows/macOS Intel 硬件不可用行保持 BLOCKED/UNEXECUTED/CANCELED 原因）。
- macOS Intel（MIN-10）与 Windows x64（MIN-9）物理 lane 已由用户取消，非产品失败、非通过；Desktop Rune 仅 macOS arm64 unsigned Preview，Windows x64 仅 compile-only。
- Gateway Beta 仅 macOS；普通 Wi-Fi-only 需 root/TUN/pf + 外部未捆绑 GPL-3.0 sing-box；高级 WireGuard 是显式 opt-in VPN，不是普通路径；全流量按 owner M1 分层（L3/L4 元数据 + 条件明文；pinned/E2E 仅元数据），当前 WP2–WP5/真机未完成。
- MIUI 内置浏览器拒绝用户 CA；Chrome/普通用户 CA 成功不泛化到所有 App/固定证书客户端；不通过 root/ADB/系统 CA/关闭 TLS 警告/绕过 pinning 解决。
- 没有本地 release build/package/tag/publish；没有操作手机/ADB；没有修改 Linear；没有合并 PR。本文件只做账本与校验。

---

[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)
