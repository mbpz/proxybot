# MIN-86 WP5 — 隔离 IPv6 TUN、pf inet6 route-to 与 TUN 观测（2026-12-31）

结论：**已实现并真实 root 验证了 SingBox Gateway 的隔离 IPv6 TUN 地址、LAN IPv6 前缀检测、`pf inet6 route-to` 规则生成/生命周期以及 TUN 观测路径。** 最终 HEAD root run `52961631111`（commit `fe703ae`）`success`：独立 IPv6 smoke 中 PF route-to 规则命中 `Evaluations: 1 / Packets: 1 / Bytes: 1400 / States: 1`，target `utun5` 的 pcap 聚合观测到 `l3_packets=2, l3_bytes=1476, l4_flows=1, records=0`；生产 Gateway 校验 `VALIDATION_RESULT: PASS`、`PASS=241 FAIL=0`、`TEST COMPLETE PASS=22 FAIL=0`，workspace crate tests 在串行模式下全部通过。功能相同的先行成功 run `52959761642`（`815834a`）结果一致（target `l3_bytes=1516`，Gateway 注入 `0→5` packets/`0→1` flows/`0→1704` bytes）。**未**声称手机级 IPv6 网关/RA 可达、全部 IPv6 流量被捕获/转发/中继、应用层明文，或 IPv6-only/双栈真机验收。

范围/边界：分支 `feat/min86-ipv6-gateway`，基于 `origin/main = 17a5384`。提交：`300c334`（实现）、`b2ba839`（utun `inet6 <local>/126` 形式）、`74629f2`/`ca603d6`（smoke 诊断）、`a85bcdc`（smoke 步骤前置）、`815834a`（客户端源地址隔离注入、PF 命中/状态诊断、workspace 测试串行）、`2daa59d`（状态文档/ADR）、`fe703ae`（仅在 `main.rs` 保留 IPv6 smoke 命令行接入，移除无关 rustfmt 重排）。不修改 Windows/显式 HTTP 代理；不改 Linear；未自行合并 PR。根证据只来自 GitHub-hosted `macos-latest` root workflow，不来自本地 root 或实体 Xiaomi 9。

## 1. 实现摘要

- **IPv6 TUN 地址**（`crates/proxybot-engine/src/gateway/tun_addresses.rs`）：专用 ULA `fd50:726f:7879::/126`，本地 `::1`、peer `::2`；`ifconfig utunX inet6 fd50:726f:7879::1/126 up`。macOS utun 拒绝 IPv4 风格 `inet6 <local> <peer>`（`SIOCAIFADDR: Invalid argument`），root run `52954584985` 已实证；`/126` 形式在 root run 中成功并生成 `fd50:726f:7879::/126` 直连路由。
- **pf 规则**（`tun_addresses.rs` / `run.rs`）：multicast `ff00::/8`、link-local `fe80::/10` 先 pass；仅对 `from <LAN IPv6 CIDR> to ! <LAN IPv6 CIDR>` 生成 `pass in quick on <iface> route-to (<tun> <peer6>) inet6 ... keep state`。仅当 `ipv6_tun_active && cidr6 非空 && peer6 非空` 时才追加 IPv6 规则并启用 `net.inet6.ip6.forwarding=1`。
- **LAN IPv6 检测**（`gateway/pf.rs`）：从 `ifconfig <lan>` 取第一个可用非 link-local/非 multicast/非 loopback/非 unspecified IPv6 前缀；运行时 state 保存 `cidr6`/`local6`/`peer6`/`ipv6_tun_active`/`ipv6_routing_active`，旧 state 缺字段按 `serde(default)` 兼容为空/false。
- **生命周期与恢复**（`gateway/run.rs`）：启动读取并保存 `net.inet6.ip6.forwarding`，安装 PF 后按需置 1；停止/崩溃恢复仅在 `ipv6_routing_active` 时恢复 IPv6 forwarding（仅当当前值为 1 且 previous 非空），失败计入 recovery errors；anchor 健康检查在 IPv6 路由启用时要求存在 `pass ... inet6 ... route-to`；PF enable token 语义不变。
- **可信上下文与观测**（`gateway/tun_capture.rs`）：`TunContextResolver` 支持 LAN IPv6 前缀方向判定；IPv6 source 在 `client-ip` 匹配时给出 `tun_source_ip`/`inferred`，无 IPv6 设备注册表映射；pcap 过滤已为 `ip or ip6`；只保留 L3/L4 聚合元数据（无 payload、无逐流 records、无 endpoint 字段）。
- **策略真值**（`proxybot-core/src/traffic.rs`）：SingBox 的 `ipv6` 从 `unsupported` 改为 `unknown`（不是 direct/captured）；注释说明 LAN IPv6 前缀存在时才路由，手机级 IPv6 gateway/RA 与完整 bypass 未证成。WireGuard 仍为 fail-closed 的 `blocked`。
- **root smoke**（`minimal/src/tun_ipv6_smoke.rs`，hidden `tun-ipv6-smoke`）及 root workflow/脚本：创建 source `utun4`（`fd51:726f:7879::1/64`）与 target `utun5`（生产 `ifconfig_ipv6_args` 配置），加载临时 anchor `com.apple/proxybot-ipv6-smoke`，注入带 payload marker 的 1400B IPv6/UDP 包（源地址为未分配给本机接口的客户端地址 `fd51:726f:7879::2`），断言 target pcap 聚合观测、无 payload/records 泄漏、停止后 stale 且 records 为空，并清理 anchor/token/forwarding6/TUN。支持 `--target-tun utun6` 注入生产 Gateway TUN。

## 2. root 失败迭代与最终证据

| Run | Commit | 结果 | 关键事实 |
| --- | --- | --- | --- |
| `52954584985` | `300c334` | failure | `ifconfig target inet6 fd50:...::1 fd50:...::2` 报 `SIOCAIFADDR: Invalid argument` |
| `52956118731` | `b2ba839` | failure | `/126` 地址、PF anchor、pcap `DLT_NULL` 成功；source pcap 见到 1 包，target pcap 为 0；`udp6_socket=error` |
| `52957222068` | `ca603d6` | failure | IPv6 smoke 前 workspace tests 并行 flake：`start_rejects_a_lease_held_by_the_other_backend` 因 transition gate 被并行测试占用而失败 |
| `52958011720` | `a85bcdc` | failure | smoke 已前置运行；source pcap `1×1400B`，target 为 `0`；注入包源地址使用了 source TUN 本机地址 `fd51:...::1`；interface-only `route-to (utunN)` fallback 被 pfctl 语法拒绝，未作为证据 |
| `52959761642` | `815834a` | **success** | 变量隔离（源地址改为未分配客户端的 `::2`）+ PF 计数诊断；独立 smoke PASS；Gateway 校验 PASS；workspace tests 串行通过 |
| `52961631111` | `fe703ae` | **success** | 最终 HEAD 复跑（仅移除 `main.rs` 无关 rustfmt 重排后）：独立 smoke PASS，PF route-to 命中 `1/1/1400/1`，target pcap `l3_packets=2, l3_bytes=1476, l4_flows=1, records=0`；Gateway 校验 PASS |

**根因/变量隔离**：失败运行未采集 PF 规则计数，因此内核具体丢弃点未完全证实；成功运行通过变量隔离显示：接口本地地址仍为 `fd51:...::1/64`、注入包源地址改为未赋给本机的 `fd51:...::2` 后，PF `inet6 route-to` 规则命中计数 `Evaluations: 1 / Packets: 1 / Bytes: 1400 / States: 1`，PF state 表出现 `ALL udp 2001:db8:6::1[9999] <- fd51:726f:7879::2[49152]`，target `utun5` pcap 聚合在最终 run 中观测到 `l3_packets=2 / l3_bytes=1476 / l4_flows=1 / l4_packets=1 / l4_bytes=1400 / records=0`，`target_device_reads packets=3 bytes=1564`（先行 run 为 `1516`/`1604`，其余计数一致）。`udp6_socket=error` 为该 root VM 无 IPv6 路由时的第二注入尝试，不作为判据。旧的 interface-only fallback 已删除（`route-to` 必须有明确下一跳；无 peer 形式不是产品证据）。

**成功 run 证据**（最终 HEAD：GitHub Actions run `52961631111`，commit `fe703ae44a67faff7e4a4088443c23e82787beb7`，artifact `gateway-root-validation-52961631111-1`，69,837 bytes；先行 run `52959761642` 数值见上）：

- `tun-ipv6-smoke.log`：`source_aggregate l3_packets=1 l3_bytes=1400 l4_flows=1`；`aggregate freshness=live l3_packets=2 l3_bytes=1476 l4_flows=1 l4_packets=1 l4_bytes=1400 records=0`；`target_device_reads packets=3 bytes=1564`；`pf_rules_after_inject` 显示上述 route-to 规则命中 `1/1/1400/1`；`TUN_IPV6_SMOKE_RESULT: PASS`。
- `ipv6-gateway-inject.log`：生产 Gateway 运行期间用临时 anchor 注入 `utun6`（`route-to (utun6 fd50:726f:7879::2)`），helper 完成。
- `run.log`：`ipv6_state phase=pf-heartbeat tun_active=True routing_active=False lan_ipv6_present=False`；`ipv6_gateway_inject phase=pf-heartbeat before_l3_packets=0 after_l3_packets=3 before_l4_flows=0 after_l4_flows=1 before_l3_bytes=0 after_l3_bytes=1552`；`VALIDATION_RESULT: PASS`；`PASS=241 FAIL=0`；`TEST COMPLETE PASS=22 FAIL=0`。
- `ipv6-probe.log`：`iface=en0 inet6_lines=1 link_local=1 usable_global_or_ula=0`（该 hosted root runner 默认接口没有可用 global/ULA IPv6 前缀）。
- `validation-summary.txt`：`exported_files: 85`、`redaction_matches: 1`、`recorded_pass_lines: 266`、`recorded_fail_lines: 0`、`VALIDATION_RESULT: PASS`、`raw_gateway_state_included: no`。
- 本地只读校验：`shasum -a 256 -c sanitized-manifest.sha256` 通过；artifact 未包含 `state.json`、singbox 配置或 handoff key。

**生产 Gateway 校验的实际覆盖与限制**：该 runner 的 LAN（`en0`）只有 link-local，没有可用 global/ULA IPv6 前缀，因此生产 Gateway 的 `cidr6` 为空、`ipv6_routing_active=false`，生产 anchor **未生成** `inet6 route-to` 规则（与 `ipv6_state_check` 的真值校验一致）。本次生产校验验证了：`utun6` 被配置了隔离 IPv6 地址 `/126`、IPv6 forwarding 仅在路由启用时置 1 并在各 stop/crash/retry 路径恢复为初始值 0、通过临时 anchor 注入的 IPv6 包使 supervisor 的 `flow_evidence` 聚合计数增长（最终 run `0→3` packets、`0→1` flows、`0→1552` bytes；先行 run `0→5`/`0→1`/`0→1704`）。生产 `en0` 的真实 LAN IPv6 前缀 route-to 规则仍仅由单元测试（`gateway::pf` 解析、`gateway::run` 规则生成/anchor 检测/恢复/故障注入）和独立 synthetic smoke 覆盖，未在真实 IPv6 LAN 上执行。

## 3. 本地验证（本切片提交前）

- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core --test contract`：19 passed。
- `proxybot-engine`：`gateway::tun_addresses` 2 passed；`gateway::pf` 1 passed；`gateway::tun_capture` 10 passed；`gateway::run` 47 passed（跳过本机外部 lease 测试）；`gateway::ui` 8 passed；`gateway::transport` 14 passed。
- `cargo test --locked --manifest-path minimal/Cargo.toml`：46 + 8 + 3 passed；`desktop`：85 + 8 passed。
- minimal bin clippy `-D warnings`、engine lib clippy `-D warnings`、Python artifact test 9 passed、`bash -n` 与 workflow YAML 解析通过。
- root workflow 中 workspace crate tests 改为 `cargo test --locked --manifest-path crates/Cargo.toml -- --test-threads=1`，避免并行测试占用全局 transition gate 造成无关 flake；未弱化任何断言。成功 run 中 `243 passed; 0 failed; 6 ignored`（engine lib）及其余 crate/integration 测试全部通过。

## 4. 诚实边界与剩余缺口

- **IPv6 观测仅为 L3/L4 聚合元数据**：无 payload、无逐流 records、无 endpoint 字段；未写入 SQLite，无逐流 UI；不声称应用层明文、TLS/HTTP 捕获、forwarded/relayed/decrypted。UI 继续标注 `scope=l3_l4_metadata_only`、`application_plaintext=false`。
- **手机级 IPv6**：未证成 phone-level IPv6 gateway/RA 可达、IPv6-only/双栈真机路径、TCP/UDP/ICMPv6 全部分类与无 in-scope IPv6 bypass；未执行 Xiaomi 9 实体测试。当前策略为 `ipv6=unknown`，WireGuard 仍 fail-closed blocked。
- **route-to 观测**：独立 smoke 使用 synthetic source `utun4` 与临时 anchor 证明 pf `inet6 route-to` 能命中/送达并进入 target pcap 聚合；生产 Gateway 的 `en0` 真实 LAN IPv6 前缀 route-to 尚未在真实 IPv6 LAN/root runner 上执行。`udp6_socket` 在 root VM 无路由时失败，不作为证据。
- **sing-box IPv6 出站/中继**：本切片未验证 sing-box 对进入 TUN 的 IPv6 包的最终出站/转发结果；`unknown` 不表示已直连成功或已捕获。
- **Xiaomi 9 与 M1**：用户裁决 A/M1 不变；不声称全流量验收。Xiaomi 9 实体验证未执行。
