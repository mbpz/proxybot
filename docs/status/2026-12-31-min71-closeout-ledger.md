# MIN-71 / FULLTEST 总纲收口账本（2026-12-31）

本报告是 MIN-71 总纲的阶段账本，**不是最终签收**。当前 `origin/main` 为 `46022eb`（PR #102 policy 路径修复合并；此前 259332a PR #100 默认 TUN 自动选空闲/拒绝复用、ebc53fb PR #101 重启恢复证据、0ae7b0a PR #99 MIN-77 真机证据、f0505b3 PR #97 总账修正等均已合并）。剩余 Linear 项为 **MIN-86、MIN-85、MIN-71（3 项）**；MIN-68、MIN-77、MIN-78、MIN-81、MIN-84 已 Done。总纲仍保持 In Progress/BLOCKED：MIN-85、MIN-86 的真实/产品门槛未完成；任何 Done 建议均须监督层复核并更新 Linear。

## 1. 剩余 8 项状态（本线证据与建议）

| Linear | 当前状态建议 | 证据 / PR / 未完成项 |
| --- | --- | --- |
| MIN-86 / T15 全流量 M1 | **In Progress（产品未完成）** | PR #87（IPv6 TUN/pf inet6/观测）、PR #91（逐类 TUN L3/L4 聚合计数，root `52968324435`/`52969406498` success）已合并；PR #98（root IPv4 UDP 转发/丢弃探针）open，head `6d5a5b3` 扩展 UDP/53 直通与 `--block-quic` UDP/443 丢弃真值，root run `53063174308` 排队中；此前 `af518bc` run `53031377488` 已验证 UDP other 实际 forwarded（PASS=242/FAIL=0，listener marker 收到、per_class/L3 增长）。M1 已由 owner 批准并不再待裁决；仍缺条件明文/pinning 分类、其余协议/IPv6 LAN 与手机 IPv6/双栈、sing-box IPv6 outbound、Xiaomi 9 逐类真机矩阵；不得把探针/聚合观测写成 M1 全量 PASS。检查点：[2026-12-31-min86-t15-closeout.md](2026-12-31-min86-t15-closeout.md)、[逐类观测切片](2026-12-31-min86-flow-class-counters.md)。 |
| MIN-77 / T06 Xiaomi 9 Gateway | **Done（监督已签收；PR #99/#101 证据与 PR #100/#102 产品修复合并）** | 真实 Xiaomi 9（`f1a524f0`）经 CI trial `52969319604`/commit `618f500` 完成产品 Gateway 运行、产品自启 PF、透明 HTTP/HTTPS/WSS 与 DB/身份/flow 证据，并恢复 DHCP/proxy NONE/VPN 关、删除用户 CA/下载物与正常重启；证据见 [2026-12-31-min77-gateway-mi9-smoke.md](2026-12-31-min77-gateway-mi9-smoke.md) 及 12 文件 MANIFEST。真机暴露的两个产品缺陷已修复并 root 验证：PR #100（默认自动选空闲 utun、拒绝复用已有接口，merge `259332a`，root `53031998402` success）、PR #102（`quic-policy` 遵循 `PROXYBOT_DATA_DIR`，merge `46022eb`，root `53032225414` success）。WSS 帧 `client_ip=127.0.0.1`/MIUI HTTP 身份缺口与 M1 剩余项仍在 MIN-86 跟踪。 |
| MIN-78 / T07 Gateway 控制/策略/恢复/WireGuard | **Done（已由监督层合并 PR #94 / 561ebf0）** | PR #94 收录 PF 缺陷修复证据：`236fb43` root `52964317326` FAIL 已由 PR #90（`dbee407`）修复并合并 `c4e99c9`；`dbee407` root `52966066778` success（PASS=241/FAIL=0、TEST COMPLETE 22/0、Section E 全 PASS、peer 46/46、crates 315/0/7）；PR #91 head `fec6fb9` root `52968324435` success（同指标；代码/workflow 与 main `9a8ada3` 等价）。物理 Mac root、Xiaomi 9 真机透明数据面、高级 WireGuard 物理互通仍 BLOCKED/UNEXECUTED，交错 MIN-77/68/86，不冒充 PASS。 |
| MIN-81 / T10 平台/浏览器覆盖账本 | **Done（已由监督层合并 PR #96 / e68f292）** | 50 格账本与验收分类（当前承诺阻塞发布 5 / 自动覆盖 24 / 当前范围外 21）已由 `scripts/t10_platform_matrix.py` 生成与校验；MIN-68/84/78 已 Done，M1 过期文字已修正；release-blocking 格由 MIN-77/85/86 继续跟踪。范围外/未执行不记 PASS。证据：[T10 矩阵](2026-12-31-t10-platform-browser-coverage-matrix.md)。 |
| MIN-84 / T13 错误/恢复/窄窗/文档一致性 | **Done（已由监督层合并 #88 / 02842e5）** | 自动错误/恢复/窄窗/长反馈/坏 sidecar/文档版本一致性证据保留（954b49d CI 工件、MANIFEST 204/204）；docs 版本修复进入长期 main；物理键盘/焦点/中文 IME/读屏/TCC 明确 outside-default-gate/UNEXECUTED（非 PASS）。[2026-12-31-min84-t13-closeout.md](2026-12-31-min84-t13-closeout.md)。 |
| MIN-68 onboarding 真机矩阵 | **Done（已由监督层合并 #89 / dc9d228）** | 普通显式代理 Lite/Desktop、Xiaomi 9 CA/HTTPS/WSS、shared profile/CA、公开 CA/QR 信息与清理证据经 MANIFEST 核对；Gateway 透明数据面移交 MIN-77/86；Desktop 物理相机 QR 实扫为 UNEXECUTED 非阻塞。见 [2026-12-31-min68-onboarding-closeout.md](2026-12-31-min68-onboarding-closeout.md)。 |
| MIN-85 / T14 最终恢复与敏感门禁 | **BLOCKED（不可签收）** | 机主已执行 root 清理：`/tmp/proxybot-gateway`、lease/transition、正式 profile 的 `quic-policy` 均移除；无残留 Gateway/Lite/sing-box/临时 HTTP 进程，测试端口无监听，utun7 消失、系统原 utun6 保留，forwarding 0/0。[2027-01-01 T14 清理检查点](2027-01-01-t14-cleanup-checkpoint.md) 记录新 host-only 预检（rc=2）：profile lease/forwarding/formal_profile/host_network PASS；仍 BLOCKED 于非 root 无法验证进程/监听/PF/launchd、临时目录中其它执行线的敏感测试残留（71 项，含 T07/D1 临时 profile 与 TMPDIR 单测桩）、未带手机检查、缺机主 attestation/截图与依赖账本。最终需在 MIN-86 等前置 Done 后更新依赖账本、机主完成 attestation，再由 root 完整执行 gate；本线不修改 Linear。 |
| MIN-71 / FULLTEST 总纲 | **保持 In Progress；等前置签收** | 本账本汇总剩余 3 项（MIN-86/85/71）；只有 MIN-86 的 M1 剩余项满足并完成 MIN-85/T14 最终恢复签收后，才可建议总纲 Done。不得用 root VM、文档、分类账本或部分切片代替最终整机验收。 |

## 2. 当前真实 CI/root 证据摘要

- **修复后的 root（代码等价 main 9a8ada3）**：`52968324435`（head `fec6fb9`，PR #91 最终 head）success；artifact `gateway-root-validation-52968324435-1`（id `18332010593`，70,139 bytes）；`exported_files: 85`、`recorded_pass_lines: 266`、`recorded_fail_lines: 0`、`TEST COMPLETE PASS=22 FAIL=0`、`PASS=241 FAIL=0`、`VALIDATION_RESULT: PASS`；Section E 四项 PASS、IPv6 smoke PASS、peer matrix 46/46。
- **PF 修复 root**：`52966066778`（head `dbee407`，main `c4e99c9` 等价）success；artifact `gateway-root-validation-52966066778-1`（id `18331605181`，70,146 bytes）；同 PASS=241/0、Section E 四项 PASS。
- **历史失败（保留，不写 PASS）**：main `236fb43` run `52964317326` FAIL（PASS=239 FAIL=2，Section E 外部 PF owner 保留）；根因是已释放持久化 PF token 在后续 start 清理旧 stopped state 时被再释放，内核 token 值可复用；PR #90 已修复（成功释放后清除 token/pf_active；旧 clean-stopped state 启动前清理 stale token）。
- **main `9a8ada3` 直接 root run** `52969406498` **success**（head `9a8ada3`，artifact `gateway-root-validation-52969406498-1`，id 18332112898，70,000 bytes）：Gateway `PASS=241 FAIL=0`、`TEST COMPLETE PASS=22 FAIL=0`、Section E `stop preserved external PF enable reference` / `released external PF enable reference` PASS、peer matrix 46/46、TUN/IPv6 smoke PASS。已被取代的 `c4e99c9` 冗余 queued runs 由监督取消，不删证据（`52966066778` 仍保留）。
- **修复后的新产品修复 root**：PR #100 head `5121aa9` run `53031998402` success（PASS=241/FAIL=0、TEST COMPLETE 22/0、Section E 全 PASS）；PR #102 head `8bdf2d4` run `53032225414` success（同指标）。PR #98 head `af518bc` run `53031377488` success：`PASS=242 FAIL=0`，`forward-gateway-inject.log` 显示 before l3=3/1552 → after l3=4/2952、`ipv4_udp_other` 0→1 包/0→1400 字节、listener `marker_packets=1/source_is_synthetic=false`、PF route-to 规则 `Packets: 1 Bytes: 1400`；新 head `6d5a5b3` 的 run `53063174308` 排队中，不提前写 PASS。
- PR #93（MIN-77/T14 handoff）、PR #94（MIN-78 closeout）、PR #96（MIN-81/T10）、PR #99/#101（MIN-77 真机证据与重启恢复）、PR #100/#102（TUN/policy 产品修复）均已合并。Linear 状态未由本线修改；MIN-78、MIN-81、MIN-77 已由监督置 Done。当前剩余 MIN-86/MIN-85/MIN-71。

## 3. 边界与下一步 handoff

- M1 已生效；不能因 PR #87/#91/#98 或 root VM 通过就关闭 MIN-86；仍需条件明文/pinning、真实 IPv6 LAN/手机 IPv6、sing-box IPv6 outbound、逐类真机矩阵与最终代码证据。
- MIN-77 已完成最小闭环并签收；T14 仍须机主 attestation/截图、其它执行线敏感临时残留清理、依赖账本在 MIN-86 Done 后更新，以及 root 完整门禁。sudo 密码/PIN 只由机主输入，本线不索取/记录，不通过 root/ADB 改手机网络或信任。
- 最终签收条件：M1 范围实际满足 + 当前最终代码 CI/root 绿 + 真机最小烟测/逐类证据 + T14 root 完整门禁/机主 attestation/敏感数据清理；任何未满足项保持 BLOCKED/UNEXECUTED，不写 PASS。
