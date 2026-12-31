# MIN-71 / FULLTEST 总纲收口账本（2026-12-31）

本报告是 MIN-71 总纲的阶段账本，**不是最终签收**。当前 `origin/main` 为 `12f86f7`（PR #95 本总账合并；此前 e68f292 PR #96 MIN-81/T10、561ebf0 PR #94 MIN-78 closeout、3c63d5f PR #93 handoff、9a8ada3 PR #91 flow-class、618f500 PR #92 checkpoint、c4e99c9 PR #90 PF fix、236fb43 PR #87 IPv6 均已合并）。剩余 Linear 项为 **MIN-86、MIN-77、MIN-85、MIN-71（4 项）**；MIN-68、MIN-78、MIN-81、MIN-84 已 Done。总纲仍保持 In Progress/BLOCKED：MIN-77、MIN-85、MIN-86 的真实/产品门槛未完成；任何 Done 建议均须监督层复核并更新 Linear。

## 1. 剩余 8 项状态（本线证据与建议）

| Linear | 当前状态建议 | 证据 / PR / 未完成项 |
| --- | --- | --- |
| MIN-86 / T15 全流量 M1 | **In Progress（产品未完成）** | PR #87（IPv6 TUN/pf inet6/观测）已合并 `236fb43`；PR #91（逐类 TUN L3/L4 聚合计数）已合并 `9a8ada3`，root run `52968324435` success（PASS=241/FAIL=0、peer 46/46、Section E PASS）。M1 已由 owner 批准并不再待裁决；仍缺路由结果（forwarded/relayed/dropped）、DNS/QUIC/其他协议与条件明文补充证据、真实 IPv6 LAN/手机 IPv6/双栈、sing-box IPv6 outbound、Xiaomi 9 逐类真机矩阵。检查点：[2026-12-31-min86-t15-closeout.md](2026-12-31-min86-t15-closeout.md)、[逐类观测切片](2026-12-31-min86-flow-class-counters.md)；不得把合成 smoke/聚合观测写成 M1 全量 PASS。 |
| MIN-77 / T06 Xiaomi 9 Gateway | **BLOCKED / UNEXECUTED** | 透明 Gateway 手机数据面仍需真实 Xiaomi 9、本机 root 上下文、标准 Wi-Fi 静态设置与用户 CA 安装，产生 HTTP/HTTPS/WSS 经 TUN/MITM 进入 DB/status 的读数并恢复 DHCP。root VM 的 PF/handoff 通过与合成 IPv6 smoke 不替代手机。可执行步骤见 [2026-12-31-min77-t14-handoff.md](2026-12-31-min77-t14-handoff.md)（已合并 `3c63d5f`）。 |
| MIN-78 / T07 Gateway 控制/策略/恢复/WireGuard | **Done（已由监督层合并 PR #94 / 561ebf0）** | PR #94 收录 PF 缺陷修复证据：`236fb43` root `52964317326` FAIL 已由 PR #90（`dbee407`）修复并合并 `c4e99c9`；`dbee407` root `52966066778` success（PASS=241/FAIL=0、TEST COMPLETE 22/0、Section E 全 PASS、peer 46/46、crates 315/0/7）；PR #91 head `fec6fb9` root `52968324435` success（同指标；代码/workflow 与 main `9a8ada3` 等价）。物理 Mac root、Xiaomi 9 真机透明数据面、高级 WireGuard 物理互通仍 BLOCKED/UNEXECUTED，交错 MIN-77/68/86，不冒充 PASS。 |
| MIN-81 / T10 平台/浏览器覆盖账本 | **Done（已由监督层合并 PR #96 / e68f292）** | 50 格账本与验收分类（当前承诺阻塞发布 5 / 自动覆盖 24 / 当前范围外 21）已由 `scripts/t10_platform_matrix.py` 生成与校验；MIN-68/84/78 已 Done，M1 过期文字已修正；release-blocking 格由 MIN-77/85/86 继续跟踪。范围外/未执行不记 PASS。证据：[T10 矩阵](2026-12-31-t10-platform-browser-coverage-matrix.md)。 |
| MIN-84 / T13 错误/恢复/窄窗/文档一致性 | **Done（已由监督层合并 #88 / 02842e5）** | 自动错误/恢复/窄窗/长反馈/坏 sidecar/文档版本一致性证据保留（954b49d CI 工件、MANIFEST 204/204）；docs 版本修复进入长期 main；物理键盘/焦点/中文 IME/读屏/TCC 明确 outside-default-gate/UNEXECUTED（非 PASS）。[2026-12-31-min84-t13-closeout.md](2026-12-31-min84-t13-closeout.md)。 |
| MIN-68 onboarding 真机矩阵 | **Done（已由监督层合并 #89 / dc9d228）** | 普通显式代理 Lite/Desktop、Xiaomi 9 CA/HTTPS/WSS、shared profile/CA、公开 CA/QR 信息与清理证据经 MANIFEST 核对；Gateway 透明数据面移交 MIN-77/86；Desktop 物理相机 QR 实扫为 UNEXECUTED 非阻塞。见 [2026-12-31-min68-onboarding-closeout.md](2026-12-31-min68-onboarding-closeout.md)。 |
| MIN-85 / T14 最终恢复与敏感门禁 | **BLOCKED（不可签收）** | T14 只读 host-only 预检（2026-12-31 20:55 CST）为 `T14_FINAL_GATE: BLOCKED`：非 root 无法验证 root 进程/监听/`/dev/pf`/launchd；正式 profile 有基线外 `quic-policy`；10 个敏感 proxybot 临时 artifact 与扫描 UNVERIFIED；缺手机检查、机主标准 UI attestation 与依赖账本。必须在 MIN-77/86 等最终真机/root 烟测稳定后由机主完成 CA/下载物清理和 attestation，再以 root 完整执行 gate；本线未删除任何真实文件/证书/进程。可执行步骤见 [2026-12-31-min77-t14-handoff.md](2026-12-31-min77-t14-handoff.md)。 |
| MIN-71 / FULLTEST 总纲 | **保持 In Progress；等前置签收** | 本账本汇总剩余 4 项（MIN-86/77/85/71）；只有 MIN-77/86 的真机/产品剩余项满足并完成 MIN-85/T14 最终恢复签收后，才可建议总纲 Done。不得用 root VM、文档、分类账本或部分切片代替最终整机验收。 |

## 2. 当前真实 CI/root 证据摘要

- **修复后的 root（代码等价 main 9a8ada3）**：`52968324435`（head `fec6fb9`，PR #91 最终 head）success；artifact `gateway-root-validation-52968324435-1`（id `18332010593`，70,139 bytes）；`exported_files: 85`、`recorded_pass_lines: 266`、`recorded_fail_lines: 0`、`TEST COMPLETE PASS=22 FAIL=0`、`PASS=241 FAIL=0`、`VALIDATION_RESULT: PASS`；Section E 四项 PASS、IPv6 smoke PASS、peer matrix 46/46。
- **PF 修复 root**：`52966066778`（head `dbee407`，main `c4e99c9` 等价）success；artifact `gateway-root-validation-52966066778-1`（id `18331605181`，70,146 bytes）；同 PASS=241/0、Section E 四项 PASS。
- **历史失败（保留，不写 PASS）**：main `236fb43` run `52964317326` FAIL（PASS=239 FAIL=2，Section E 外部 PF owner 保留）；根因是已释放持久化 PF token 在后续 start 清理旧 stopped state 时被再释放，内核 token 值可复用；PR #90 已修复（成功释放后清除 token/pf_active；旧 clean-stopped state 启动前清理 stale token）。
- **main `9a8ada3` 直接 root run** `52969406498` **success**（head `9a8ada3`，artifact `gateway-root-validation-52969406498-1`，id 18332112898，70,000 bytes）：Gateway `PASS=241 FAIL=0`、`TEST COMPLETE PASS=22 FAIL=0`、Section E `stop preserved external PF enable reference` / `released external PF enable reference` PASS、peer matrix 46/46、TUN/IPv6 smoke PASS。已被取代的 `c4e99c9` 冗余 queued runs 由监督取消，不删证据（`52966066778` 仍保留）。
- PR #93（MIN-77/T14 handoff）已合并 `3c63d5f`，PR #94（MIN-78 closeout）已合并 `561ebf0`，PR #96（MIN-81/T10）已合并 `e68f292`。Linear 状态未由本线修改；MIN-78、MIN-81 已由监督置 Done。当前剩余 MIN-86/MIN-77/MIN-85/MIN-71。

## 3. 边界与下一步 handoff

- M1 已生效；不能因 PR #87/#91 合并、或 root VM 通过就关闭 MIN-86；仍需 WP3–WP7 的实际实现/证据和 Xiaomi 9 真机逐类读数。
- MIN-77/85 必须由机主在终端输入 sudo 密码并在手机标准 UI 完成 PIN/CA/网络恢复；本线不索取/记录密码，不通过 root/ADB 改手机网络或信任。PR #93 给出具体命令、隔离 profile、CA 安装、HTTP/HTTPS/WSS、恢复与 T14 attestation 步骤。
- 最终签收条件：M1 范围实际满足 + 当前最终代码 CI/root 绿 + 真机最小烟测/逐类证据 + T14 root 完整门禁/机主 attestation/敏感数据清理；任何未满足项保持 BLOCKED/UNEXECUTED，不写 PASS。
