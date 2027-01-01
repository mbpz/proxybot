# MIN-71 / FULLTEST 总纲收口账本（2026-12-31）

> **最终签收（2027-01-01）**：本文下方是签收前的阶段快照。机主 `zeng doug` 已在
> Xiaomi 9 `f1a524f0` 完成确认，root gate 于 14:29:35 CST 返回 `PASS`、退出码 0、
> `BLOCKERS=0`，12 项全部通过；随后 Linear `MIN-85` 与父项 `MIN-71` 均置 Done，Mini team
> 无任何 active issue。最终证据与哈希见 [T14 最终签收](2027-01-01-t14-final-signoff.md)。
> 下文所有“剩余/In Progress/BLOCKED/等待机主材料”文字均为历史阶段记录。

本报告是 MIN-71 总纲的阶段账本，**不是最终签收**。当前 `origin/main` 为 `d472eb4`（PR #111 T14 账本更新合并；此前 0f4e2bd PR #110 T14 父级依赖修复、a506916 PR #109 IPv4 ICMP 探针、084aa31 PR #108、82a6648 PR #107 MIN-86 收敛、e395289 PR #105 IPv6 转发探针、3f8888c PR #104 QUIC 直接转发等均已合并）。剩余 Linear 项为 **MIN-85、MIN-71（2 项）**；MIN-68、MIN-77、MIN-78、MIN-81、MIN-84、MIN-86 已 Done。总纲仍保持 In Progress：MIN-85/T14 的机主 attestation/截图与 root 完整门禁未完成；只有 T14 真正签收后才可建议总纲 Done。

## 1. 剩余 8 项状态（本线证据与建议）

| Linear | 当前状态建议 | 证据 / PR / 未完成项 |
| --- | --- | --- |
| MIN-86 / T15 全流量 M1 | **Done（监督 2027-01-01 按 M1 签收；收敛报告 PR #107 + ICMP PR #109）** | 已合并：PR #87 IPv6 TUN/pf、PR #91 逐类 L3/L4 聚合计数、PR #98 UDP other/53 转发与 blocked QUIC 丢弃、PR #104 默认 UDP/443 转发、PR #105 生产 sing-box IPv6 UDP 转发、PR #109 IPv4 ICMP echo request/reply 转发。最终 PR #109 head `846d5c4` root `53075650377` **success**：`PASS=280/FAIL=0`、`TEST COMPLETE 22/0`、`VALIDATION_RESULT PASS`、`exported_files=97`、`recorded_pass_lines=305`；ICMP 日志显示 echo reply 返回源 utun、生产 l3 4→6/2952→3228、`ipv4_other` 0→2/0→124B、PF route-to 显式 `no state` 命中 1 包/62B、临时路由 `removed=true`。历史 ICMP 失败 run `53070859320`/`53071981495`/`53072698842` 均 `PASS=279/FAIL=1` 保留不写 PASS；PR #110 修复 T14 gate 把父级 MIN-71 当 required 的循环依赖。M1 的 UNEXECUTED 边界（真实手机 IPv6 当前 LAN 无前缀、真实手机 per-class 未再跑、TCP non-80/443/IPv6 TCP 逐类 outcome 探针）在 [MIN-86 收敛报告](2027-01-01-min86-t15-m1-convergence.md) 明确列出，不写 PASS。 |
| MIN-77 / T06 Xiaomi 9 Gateway | **Done（监督已签收；PR #99/#101 证据与 PR #100/#102 产品修复合并）** | 真实 Xiaomi 9（`f1a524f0`）经 CI trial `52969319604`/commit `618f500` 完成产品 Gateway 运行、产品自启 PF、透明 HTTP/HTTPS/WSS 与 DB/身份/flow 证据，并恢复 DHCP/proxy NONE/VPN 关、删除用户 CA/下载物与正常重启；证据见 [2026-12-31-min77-gateway-mi9-smoke.md](2026-12-31-min77-gateway-mi9-smoke.md) 及 12 文件 MANIFEST。真机暴露的两个产品缺陷已修复并 root 验证：PR #100（默认自动选空闲 utun、拒绝复用已有接口，merge `259332a`，root `53031998402` success）、PR #102（`quic-policy` 遵循 `PROXYBOT_DATA_DIR`，merge `46022eb`，root `53032225414` success）。WSS 帧 `client_ip=127.0.0.1`/MIUI HTTP 身份缺口与 M1 剩余项仍在 MIN-86 跟踪。 |
| MIN-78 / T07 Gateway 控制/策略/恢复/WireGuard | **Done（已由监督层合并 PR #94 / 561ebf0）** | PR #94 收录 PF 缺陷修复证据：`236fb43` root `52964317326` FAIL 已由 PR #90（`dbee407`）修复并合并 `c4e99c9`；`dbee407` root `52966066778` success（PASS=241/FAIL=0、TEST COMPLETE 22/0、Section E 全 PASS、peer 46/46、crates 315/0/7）；PR #91 head `fec6fb9` root `52968324435` success（同指标；代码/workflow 与 main `9a8ada3` 等价）。物理 Mac root、Xiaomi 9 真机透明数据面、高级 WireGuard 物理互通仍 BLOCKED/UNEXECUTED，交错 MIN-77/68/86，不冒充 PASS。 |
| MIN-81 / T10 平台/浏览器覆盖账本 | **Done（已由监督层合并 PR #96 / e68f292）** | 50 格账本与验收分类（当前承诺阻塞发布 5 / 自动覆盖 24 / 当前范围外 21）已由 `scripts/t10_platform_matrix.py` 生成与校验；MIN-68/84/78 已 Done，M1 过期文字已修正；release-blocking 格由 MIN-77/85/86 继续跟踪。范围外/未执行不记 PASS。证据：[T10 矩阵](2026-12-31-t10-platform-browser-coverage-matrix.md)。 |
| MIN-84 / T13 错误/恢复/窄窗/文档一致性 | **Done（已由监督层合并 #88 / 02842e5）** | 自动错误/恢复/窄窗/长反馈/坏 sidecar/文档版本一致性证据保留（954b49d CI 工件、MANIFEST 204/204）；docs 版本修复进入长期 main；物理键盘/焦点/中文 IME/读屏/TCC 明确 outside-default-gate/UNEXECUTED（非 PASS）。[2026-12-31-min84-t13-closeout.md](2026-12-31-min84-t13-closeout.md)。 |
| MIN-68 onboarding 真机矩阵 | **Done（已由监督层合并 #89 / dc9d228）** | 普通显式代理 Lite/Desktop、Xiaomi 9 CA/HTTPS/WSS、shared profile/CA、公开 CA/QR 信息与清理证据经 MANIFEST 核对；Gateway 透明数据面移交 MIN-77/86；Desktop 物理相机 QR 实扫为 UNEXECUTED 非阻塞。见 [2026-12-31-min68-onboarding-closeout.md](2026-12-31-min68-onboarding-closeout.md)。 |
| MIN-85 / T14 最终恢复与敏感门禁 | **BLOCKED（外部机主材料缺失；不可签收）** | 清理与只读验证已通过：正式 profile/lease/forwarding/temp_sensitive/host_network PASS；不带 `--host-only` 的非 root gate 中 `phone_state=PASS`（DHCP、代理 NONE、Wi-Fi validated、无 VPN、无下载物、无 ProxyBot CA 仅由机主 UI 证明）。PR #110 已修复 gate 的父级循环依赖（`MIN-71` 不再 required 且 `blocks_t14=false`）；监督 PR #111 已把依赖账本置 `all_required_done=true`（MIN-86 Done）。**明确外部 BLOCKED：机主 attestation 与 4 张脱敏截图（用户 CA before/after、Wi-Fi DHCP/代理无、下载物清理）尚未提供；本线不伪造/代签。** 草稿与清单在仓库外；机主提供后由 root 完整执行 `t14_final_gate.py`（进程/监听/PF/launchd 等）。 |
| MIN-71 / FULLTEST 总纲 | **保持 In Progress；等 MIN-85/T14 签收** | 本账本汇总剩余 2 项（MIN-85/71）；MIN-86 已 Done、MIN-77 等已完成。只有 MIN-85/T14 最终恢复签收后，才可建议总纲 Done。不得用 root VM、文档、分类账本或部分切片代替最终整机验收。 |

## 2. 当前真实 CI/root 证据摘要

- **修复后的 root（代码等价 main 9a8ada3）**：`52968324435`（head `fec6fb9`，PR #91 最终 head）success；artifact `gateway-root-validation-52968324435-1`（id `18332010593`，70,139 bytes）；`exported_files: 85`、`recorded_pass_lines: 266`、`recorded_fail_lines: 0`、`TEST COMPLETE PASS=22 FAIL=0`、`PASS=241 FAIL=0`、`VALIDATION_RESULT: PASS`；Section E 四项 PASS、IPv6 smoke PASS、peer matrix 46/46。
- **PF 修复 root**：`52966066778`（head `dbee407`，main `c4e99c9` 等价）success；artifact `gateway-root-validation-52966066778-1`（id `18331605181`，70,146 bytes）；同 PASS=241/0、Section E 四项 PASS。
- **历史失败（保留，不写 PASS）**：main `236fb43` run `52964317326` FAIL（PASS=239 FAIL=2，Section E 外部 PF owner 保留）；根因是已释放持久化 PF token 在后续 start 清理旧 stopped state 时被再释放，内核 token 值可复用；PR #90 已修复（成功释放后清除 token/pf_active；旧 clean-stopped state 启动前清理 stale token）。
- **main `9a8ada3` 直接 root run** `52969406498` **success**（head `9a8ada3`，artifact `gateway-root-validation-52969406498-1`，id 18332112898，70,000 bytes）：Gateway `PASS=241 FAIL=0`、`TEST COMPLETE PASS=22 FAIL=0`、Section E `stop preserved external PF enable reference` / `released external PF enable reference` PASS、peer matrix 46/46、TUN/IPv6 smoke PASS。已被取代的 `c4e99c9` 冗余 queued runs 由监督取消，不删证据（`52966066778` 仍保留）。
- **修复后的新产品修复 root**：PR #100 head `5121aa9` run `53031998402` success（PASS=241/FAIL=0、TEST COMPLETE 22/0、Section E 全 PASS）；PR #102 head `8bdf2d4` run `53032225414` success（同指标）。PR #98 head `af518bc` run `53031377488` success：`PASS=242 FAIL=0`，`forward-gateway-inject.log` 显示 before l3=3/1552 → after l3=4/2952、`ipv4_udp_other` 0→1 包/0→1400 字节、listener `marker_packets=1/source_is_synthetic=false`、PF route-to 规则 `Packets: 1 Bytes: 1400`；后续 head `6d5a5b3` 的 run `53063174308` success（PASS=277/0，见下）。
- **最终 MIN-86 root**：PR #109 head `846d5c4` run `53075650377` success（`PASS=280 FAIL=0`、`TEST COMPLETE 22/0`、`VALIDATION_RESULT PASS`、`exported_files=97`、`recorded_pass_lines=305`、`recorded_fail_lines=0`）；`forward-gateway-icmp.log` 严格证明 echo reply 回源 utun、生产 l3 6→8/3104→3228、`ipv4_other` 0→2/0→124B、PF `no state` route-to 1/62、`cleanup_route ... removed=true`。此前 PR #105 head `3474a04` run `53068538860` success（PASS=279/0；IPv6 UDP 转发到非回环 ULA listener，alias 清理）、PR #104 head `2aebb5c` run `53065892573` success（PASS=278/0；默认 UDP/443 转发）、PR #98 head `6d5a5b3` run `53063174308` success（PASS=277/0；UDP/53 转发与 blocked QUIC 丢弃）。
- PR #93（MIN-77/T14 handoff）、PR #94（MIN-78 closeout）、PR #96（MIN-81/T10）、PR #99/#101（MIN-77 真机证据与重启恢复）、PR #100/#102（TUN/policy 产品修复）、PR #107/#109（MIN-86 收敛/ICMP 探针）、PR #108（T14 手机检查证据）、PR #110/#111（T14 父级依赖修复/账本）均已合并。Linear 状态未由本线修改；MIN-78、MIN-81、MIN-77、MIN-86 已由监督置 Done；当前剩余 MIN-85/MIN-71。

## 3. 边界与下一步 handoff

- MIN-86 已由监督 2027-01-01 按 M1 签收；UNEXECUTED 边界（真实手机 IPv6 缺 LAN IPv6 前缀、真机 per-class 未再跑、TCP non-80/443/IPv6 TCP 逐类 outcome 探针）在收敛报告保留，不写成 PASS。
- MIN-77 已完成最小闭环并签收；T14 仍须机主 attestation/截图（外部 BLOCKED）、root 完整门禁（非 root 无法验证进程/监听/PF/launchd）。依赖账本已由监督更新为 `all_required_done=true`，MIN-71 由 PR #110 改为不阻塞 T14、在 T14 后收口。sudo 密码/PIN 只由机主输入，本线不索取/记录，不通过 root/ADB 改手机网络或信任。
- 最终签收条件：M1 范围实际满足 + 当前最终代码 CI/root 绿 + 真机最小烟测/逐类证据 + T14 root 完整门禁/机主 attestation/敏感数据清理；任何未满足项保持 BLOCKED/UNEXECUTED，不写 PASS。
