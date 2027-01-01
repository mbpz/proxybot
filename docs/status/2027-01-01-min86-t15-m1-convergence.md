# MIN-86 / T15 M1 收敛报告：逐类 L3/L4 观测、路由结果、条件明文与真实/环境证据（2027-01-01）

**结论：MIN-86/T15 已由监督层于 2027-01-01 按已批准 M1 签收 Done（PR #107 收敛报告 + PR #109 IPv4 ICMP 探针；Linear 已置 Done）。** 本报告记录最终证据与仍然存在的 UNEXECUTED 环境/范围边界，不把它们写成 PASS。M1 定义（owner 2026-12-31 已生效，不再是待裁决项）：范围内流量至少具备 L3/L4 元数据；仅客户端信任用户 CA 且不 pinning 时提供 HTTP/HTTPS 条件明文；pinned/E2E 仅元数据；蜂窝、同 LAN、组播/广播、发往 VPN 端点、未到网关为明示排除。**本报告不把 UNEXECUTED 写成 PASS：** 当前测试 LAN 无可用 global/ULA IPv6 前缀，真实手机 IPv6/双栈/仅 IPv6 流量无法在普通用户 UI 下产生；真实手机完整 15 类逐项矩阵也没有在 per-class 上线后再跑一轮（按监督要求不再扰动已恢复的手机；曾准备 metadata-only 烟测但用户跳过，隔离环境已清理）。这些是环境/取舍受限的 UNEXECUTED，不是产品能力已证明失败。

- 最终代码基线：`origin/main` `d472eb4`（PR #109 merge `a506916`、PR #110 T14 父级依赖修复 merge `0f4e2bd`、PR #111 账本 merge `d472eb4`；此前 PR #105/#107/#108/#106/#104/#98/#87/#90/#91/#99/#100/#101/#102/#103 均已合并）。文档提交不改变产品代码。
- 本轮未本地 release build/package，未改 Linear；root 证据均来自 GitHub-hosted macOS root workflow。

## 1. M1 能力与逐项证据

### 1.1 逐类 L3/L4 元数据（WP3–WP5）

- `proxybot-core`/engine 实现 15 个稳定 `FlowClass` 的 payload-free 聚合计数：IPv4/IPv6 × TCP 80/443/other、UDP 53/443/other、IPv4 other、IPv6 ICMPv6/other。未知协议/分片/缺端口保守归 `*_other`；未知 IP version 返回无类别；收到有效包后 per_class 各键显式为 0，unavailable 时为空 unknown，不伪造零；逐类包/字节之和等于 L3 总数。
- 投影到 Gateway state / core view / Lite Web / Desktop 面板；不记录端点、逐流、payload 或应用明文。[PR #91 已合并 `9a8ada3`；报告](2026-12-31-min86-flow-class-counters.md)
- root 脚本 `flow_state_check` 校验 `per_class` 仅含允许类别与 `packets/bytes`（null 或非负整数）；root runs `52968324435`、`52969406498` 通过。
- 真实 Xiaomi 9（MIN-77 工件 `618f500`）**早于 PR #91**，其 state 无 `per_class`；该轮确有 9 条请求、226 条 TLS attempt、3 条 WSS 帧与 L3/L4 聚合（live `l3_packets=129/l3_bytes=40753/l4_flows=15` 增长到停止时 `3904/819535/498`），但逐类真实手机数值仍见 §3 UNEXECUTED。

### 1.2 路由结果 forwarded/relayed/dropped（WP3）

通过生产外部 `sing-box 1.14.4`（未修改 GPL-3.0、`with_gvisor`）与真实生产 TUN/pf 的 root 探针证明；探针只用临时 source utun + 临时 pf anchor，不改生产 anchor/forwarding/handoff：

| 类别/策略 | 证据（root artifact） | 结果 |
| --- | --- | --- |
| IPv4 UDP other → forwarded | run `53031377488`（PR #98 前序 head `af518bc`）`PASS=242/FAIL=0`；before l3=3/1552 → after 4/2952，`ipv4_udp_other` 0→1 包/0→1400B；listener marker=1、`source_is_synthetic=false`；PF route-to `Packets: 1 Bytes: 1400` | **PASS** |
| IPv4 UDP/53 (DNS 元数据) → forwarded | run `53063174308`（PR #98 head `6d5a5b3`，`PASS=277/FAIL=0`）；`ipv4_udp_53` 0→1 包/0→1400B；listener 收到 marker、非 synthetic | **PASS** |
| IPv4 UDP/443 (QUIC) 默认策略 → forwarded | run `53065892573`（PR #104 head `2aebb5c`，`PASS=278/FAIL=0`）；`ipv4_udp_443` 0→1 包/0→1400B；listener 收到 marker、非 synthetic | **PASS** |
| IPv4 UDP/443 `--block-quic` → dropped | run `53063174308` D2 阶段 `PASS=277/FAIL=0`；Gateway state `block_quic=true`、status `quic=blocked/uninspected`；`ipv4_udp_443` 1 包/1400B 进入 TUN，但 host listener `packets=0/marker=0`（8s 含 500ms 静默等待）；仅入 TUN 且未交付 | **PASS** |
| IPv6 UDP other → forwarded through production sing-box | run `53068538860`（PR #105 最终 head `3474a04`，`PASS=279/FAIL=0`）；root 内新增确定本地 ULA alias `fd52:726f:7879::1/128` 到 lo0，listener 绑该地址；生产 `ipv6_udp_other` 1→2 包/1400→2800B、l3 3→4 包/1632→3032B；listener marker=1、非 synthetic；PF route-to `Packets: 1 Bytes: 1400`；alias 精确移除 | **PASS** |
| IPv4 ICMP echo → forwarded and echo reply returned | PR #109 最终 head `846d5c4` root `53075650377`（`PASS=280/FAIL=0`）；源 utun `utun4` 观察到匹配 echo reply（id/seq/payload marker，`reply_received=true/unparsed=0`）；生产 `ipv4_other` 0→2 包/0→124B、l3 6→8/3104→3228；PF route-to 显式 `no state` `Evaluations: 1/Packets: 1/Bytes: 62/States: 0`；回程 host route 添加与 `route delete`（`removed=true`）清理 | **PASS** |
| TCP 80/443 HTTP/HTTPS/WSS | 真实 Xiaomi 9 透明路径：HTTPS/WSS 经用户 CA 捕获并入库；见 §1.3 与 MIN-77 报告 | **PASS（条件明文）** |
| TCP 非 80/443、IPv4 其他协议、IPv6 TCP/ICMPv6 的实际最终 outcome | 产品策略 final direct（TCP other/UDP/IPv4 other）或按 IPv6 路由；逐类计数/分类已有单测与 root 校验；历史真机轮验证 TCP 8080/ICMP 可达与聚合，但未对每一类都在最终代码上做“生产 sing-box 转发/丢弃”探针 | **UNEXECUTED（outcome 逐类探针）**；不得写成全部已证明 forwarded/dropped；IPv4 ICMP 已由 PR #109 证明 |

历史失败保留：PR #105 head `94bc6c3` 的 root run `53067200810` 为 `PASS=278/FAIL=1`：`::1` 回环目的 IPv6 包在到达生产 TUN 前未使计数增长，listener packets=0。根因是 macOS 对回环目的 IPv6 的特殊处理，不是 sing-box 收到后丢弃；最终 head 改为非回环本机 ULA alias 后 `3474a04` root `53068538860` PASS=279/0。旧 `5e20662`/`8777a41` 的 run 因 `peer6` 字段错误被取消/未记 PASS；`peer6` 修正有回归测试覆盖（IPv4 `peer` 正确但 IPv6 `peer6` 错误时必须拒绝）。PR #109 的 ICMP 探针历史 head `c48d3bc`/`e5f9ecc`/`3acfeb6` root 均 `PASS=279/FAIL=1`（echo reply 未回源 utun）；依次定位为 PF route-to 隐式 state 复用、显式 `no state` 后仍需 synthetic 回程 host route；最终 head 添加 `/32` host route（清理 `removed=true`）后 `53075650377` PASS=280/0。中间 head `6de60d5` 的 cleanup 校验失败 run `53074708908` 亦保留历史，未记 PASS。

### 1.3 条件明文、pinning/E2E 与真实 Xiaomi 9（WP6/WP7）

真实 Xiaomi 9 `f1a524f0`，CI trial `52969319604`/commit `618f500`（含 PF 修复）：[MIN-77 真机报告与 12 文件 MANIFEST](2026-12-31-min77-gateway-mi9-smoke.md)。

- 产品 `gateway start` 真实运行（显式空闲 `utun7`；主机已有系统 `utun6` 保留），产品自启 PF/anchor、forwarding=1；stop 后 PF Disabled、anchor 空、utun7 移除、系统 utun6 保留、forwarding 0/0。
- 信任用户 CA 的 Chrome：`example.com` HTTPS 200/577B、`neverssl.com` HTTPS 200/6365B，`source_type=gateway`、`client_ip=192.168.3.235`、`identity_source=tun_source_ip`、`confidence=inferred`；WSS `echo.websocket.org` 捕获 3 帧（s2c 32B、c2s 18B 测试文本、s2c 回显），TLS `passthrough=0`。
- 不信任用户 CA / 可能 pinning 的 MIUI 后台应用：大量 TLS 握手 `CertificateUnknown` 失败，没有产生对应 HTTP/HTTPS 明文请求行；只有 TLS attempt 与 L3/L4 元数据，未绕过警告/pinning。这支持“仅信任用户 CA 且不 pinning 才条件明文，其余仅元数据”的边界。
- 已知身份缺口（不冒充）：系统浏览器纯 HTTP 请求 `client_ip=NULL`/`unknown`；`ws_frames.client_ip=127.0.0.1` 是 handoff peer 而非手机身份；后台 APP pinned 失败不产生应用明文。M1 元数据覆盖不依赖明文，但这些缺口限制逐请求身份/帧归属声明，后续产品修复项。

### 1.4 真机暴露并已修复的产品缺陷

- PR #100（merge `259332a`，root `53031998402` success）：默认 TUN 自动选择空闲接口（优先 utun6）、拒绝复用/修改已有接口；修复真实主机系统 utun6 占用导致 `resource busy`/地址污染的问题。
- PR #102（merge `46022eb`，root `53032225414` success）：`quic-policy` 写入遵循 `PROXYBOT_DATA_DIR`，修复隔离测试污染正式 profile、导致 T14 formal_profile 基线偏差的问题。
- 两项均有单元测试与真实主机清理/恢复证据；具体真机验证见 MIN-77 报告。

## 2. 最终 main 验证

- 合并 PR #105 的最终代码等价 head `3474a04`：root run `53068538860` **success**，`PASS=279 FAIL=0`、`TEST COMPLETE PASS=22 FAIL=0`、`VALIDATION_RESULT: PASS`、`exported_files=96`、`recorded_pass_lines=304`，含 IPv4 UDP other/53/443 direct、UDP/443 blocked-quic、IPv6 UDP other forwarded、真实 PF/TUN/stop/crash/外部 PF owner/peer matrix/IPv6 ingress 全部通过。
- PR #105 检查：Minimal CLI（macOS/Windows）、Supply-chain、Desktop trial 全绿；PR #104 检查与 root 亦全绿（merge `3f8888c`）。
- **直接 main root run `53069517590` success**（head `ab49346`，代码等价 `3474a04`）：`PASS=279 FAIL=0`、`TEST COMPLETE PASS=22 FAIL=0`、`VALIDATION_RESULT: PASS`、`exported_files=96`、`recorded_pass_lines=304`、`recorded_fail_lines=0`。main 直接证据已补齐。
- **PR #109 最终 head `846d5c4` root `53075650377` success**：`PASS=280 FAIL=0`、`TEST COMPLETE 22/0`、`VALIDATION_RESULT PASS`、`exported_files=97`、`recorded_pass_lines=305`、`recorded_fail_lines=0`；包含 IPv4 ICMP echo request/reply 严格验证与 route cleanup。
- **main 最终代码 `d472eb4` 直接 root run `53097979622` success**：`PASS=280 FAIL=0`、`TEST COMPLETE PASS=22 FAIL=0`、`VALIDATION_RESULT PASS`、`exported_files=97`、`recorded_pass_lines=305`、`recorded_fail_lines=0`（terminal result 已取得后记录）。

## 3. 明确 UNEXECUTED / 受限项（不写 PASS）

1. **真实手机 IPv6 / 双栈 / 仅 IPv6：** 当前 LAN 无 global/ULA IPv6 前缀（主机 `cidr6=""`、`ipv6_routing_active=false`；手机 Wi‑Fi 仅链路本地），普通用户 UI 无法产生真实 IPv6 流量。产品隔离 IPv6 TUN/pf/观测与生产 sing-box IPv6 UDP 转发已由 root 证明，但“真实 IPv6 LAN 上手机 IPv6 数据面”仍未执行。若验收必须包含该格，需先提供带 IPv6 前缀的 LAN 再补真机烟测。
2. **真实手机 15 类逐项矩阵：** 历史 Xiaomi 9 真机轮（main `236fb43`、trial `52964473601`；[报告与脱敏结果](2026-12-31-android-final-physical-validation.md) 已随本 PR 收录）实测了 HTTPS/WSS、默认 QUIC、`--block-quic` 回退、TCP 非 80/443（portquiz:8080）、UDP/53、其他 UDP（WebRTC STUN）、ICMP（ping 3/3、L3 +6）与恢复，但早于 per-class 合并且使用聚合计数；MIN-77 真机轮（`618f500`）同样早于 per-class。未再跑 per-class 真机轮（按监督要求不再扰动已恢复手机；曾准备 metadata-only 烟测但用户跳过并已清理）。`per_class` 的分类正确性/聚合不变式/UI 由 core/engine/JS 单测与 root flow_state_check 覆盖，但不能写成“已在真机逐格验证 per_class 数值”。当前保留 MIN-86 的 Done 建议以 §1 的自动化/最终 root/历史真机证据为准。
3. **TCP 非 80/443、IPv6 TCP/ICMPv6 的逐类生产 outcome 探针：** 历史真机轮已验证 TCP 非 80/443 与 ICMP 的可达/聚合计数（见上）；IPv4 ICMP 已由 PR #109 root 证明 forwarded + echo reply。TCP 非 80/443、IPv6 TCP/ICMPv6 的最终代码逐类 forwarded/dropped 探针未全部实现；产品策略、逐类计数与边界已实现/测试，未证明部分标记 UNEXECUTED，未用推断写成 forwarded/dropped。
4. **DNS/QUIC 明文：** 按 M1 只做 L3/L4 元数据，不承诺解密；UDP/53 与 UDP/443 的转发/阻断行为已测，不声称 QUIC/DNS 内容可读。
5. **手机/宿主最终签收：** 归 MIN-85/T14；见 [2027-01-01 T14 清理检查点](2027-01-01-t14-cleanup-checkpoint.md)。清理后正式 profile/lease/forwarding/temp_sensitive/host_network PASS、非 root 完整门禁中 `phone_state=PASS`；依赖账本已由监督更新（PR #111，`all_required_done=true`，MIN-71 不阻塞 T14）。仍缺机主 attestation/截图（外部 BLOCKED）与 root 完整 `t14_final_gate.py`。

## 4. 状态建议

- **MIN-86/T15：** 已由监督 2027-01-01 按 M1 置 Done；保留 §3 的 UNEXECUTED 环境/范围边界。最终证据包含 PR #87/#91/#98/#104/#105/#109 与 main/PR root 记录。
- **MIN-85/T14：** 待机主 attestation/截图（外部 BLOCKED）与 root 完整 `t14_final_gate.py` 后才可 Done。PR #110 已修复 gate 的父级循环依赖（MIN-71 不再 required、`blocks_t14=false`）；监督 PR #111 已把依赖账本置 `all_required_done=true`。本报告不修改 gate 或 Linear。
- **MIN-71：** 保持 In Progress，等 MIN-85/T14 真正完成后收口。
