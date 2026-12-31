# MIN-78 / FULLTEST-T07 Gateway 控制、策略、恢复与高级 WireGuard 最终矩阵

日期：2026-12-31。执行：DeepSeek Harness D14。

> **2026-12-31 收口更新：** 本文件保留 `850eba2` 基线的 24 项详细矩阵与历史失败/修复记录；按监督 20:12 更新门禁的收口 gap table、PF 外部引用失败/修复（main `236fb43` run `52964317326` 失败历史；PR #90 `dbee407` 合入 main `c4e99c9`，修复后 root run `52966066778` `PASS=241 FAIL=0` 且 Section E 全 PASS）、以及最终状态建议见 [2026-12-31-min78-t07-closeout.md](2026-12-31-min78-t07-closeout.md)（该文件更新本矩阵末尾“保持 In Progress”的建议：修复后在更新门禁下建议 T07 Done；物理 Mac/Xiaomi 9/WireGuard 真机互通仍 BLOCKED/UNEXECUTED 并交接 MIN-68/77/86；main `c4e99c9` 的 root run `52968276365` 待完成后补直接 main 证据）。

## 基线与产物

- 分支基线 main：`9408678`（已合并 PR #75 `701c4f5` 与 PR #74 `e6abdf2`；PR #75 head `2433fc6`）
- 最终 main：`850eba2`（PR #80 已由监督代理合并，含本分支全部代码与 CI 提交；后续包含 #81/#82/#76）
- 分支：`test/min78-t07-final-matrix`，head `c89d6a81c4662e1b551527e3171a18560c672577`；PR：https://github.com/mbpz/proxybot/pull/80 （不合并、不改 Linear）
- 修复 commit：`e85d537, 0bb1778, b174f65, c89d6a8`；测试/CI commit：`0bb1778, c89d6a8`
- 修复后 root CI run：https://github.com/mbpz/proxybot/actions/runs/52935206854 （head `c89d6a81c4662e1b551527e3171a18560c672577`，workflow_dispatch，GitHub-hosted ephemeral macOS arm64 VM；不是物理 Mac）
- 只读工件：`gateway-root-validation-52935206854-1` id `18316659579`，digest `sha256:cab416f3f755b5498d5a71dd29bdabcf1bf8ec430c65098d7e06c585d263bc2a`；导出文件与 SHA-256 manifest 由 artifact job 生成并在本地 `--verify` 复核
- 最终 main `850eba2` root CI run：https://github.com/mbpz/proxybot/actions/runs/52936754088 （workflow_dispatch，GitHub-hosted ephemeral macOS arm64 VM；不是物理 Mac），主体 root validation `PASS=204 FAIL=0`、`VALIDATION_RESULT: PASS`、peer CLI matrix 46/46 PASS；只读工件 `gateway-root-validation-52936754088-1` id `18317204954`，digest `sha256:56132c2e54cbe85b477c49692a19b803ea2a6ffdedd20fc20d51d1fbf087abda`（82 文件，本地 `--verify` 通过）

## 历史失败输入（不能算通过）

- main `e6abdf2` 的 root CI run `52929764216` 失败：`CAPABILITY_RESULT: PASS`，`PASS=42 FAIL=12`，`VALIDATION_RESULT: FAIL`；artifact `gateway-root-validation-52929764216-1` id `18315411335`，digest `sha256:a2ea896669d84412e814457fd74f29516cb70f691cbc076e94e664a41ac44bac`（37 文件，已脱敏，无 raw state）。失败点为真实 launchd start/restart 均报 `gateway service did not reach running`，最终 state `exit_reason=startup_failed`。
- 根因：PR #75 的 `output("pfctl", ["-E"])` 只捕获 stdout；当前 macOS 的 `pfctl -E` 将 `Token : <n>` 写到 stderr（本轮 root CI 探针 `pf-enable-probe.log` 记录实际 stdout/stderr 与 exit_code）。token 解析失败 → `install_pf` 失败 → startup_failed；同时 `pfctl -X` 在 supervisor 已释放 token 后重复执行会返回非零，导致 stop/retry/restart 无法收敛。
- 中间修复验证：run `52931290089`（head `0bb1778`）`PASS=203 FAIL=1`，唯一失败为 PF heartbeat 恢复后 `utun6 remains`；定位为 heartbeat 的 `pf_unhealthy` 分支未终止仍存活的 sing-box 子进程，随后补修 `b174f65` 并重跑。
- 中间验证：run `52932999139`（head `b174f65`）主体 root validation 已 `PASS=204 FAIL=0`、`VALIDATION_RESULT: PASS`（stderr token、PF anchor、心跳杀 child、utun 清理、handoff、stop/start/recovery、external PF ref 均过），仅末尾 peer CLI matrix 的 endpoint-hints 失败：rotate-server 后的 reissue/rotate-key 未显式传 `--lan-ip`，使用 runner 自动检测 LAN IP，导致与断言 IP 不一致（非产品失败）。脚本已为所有 add/reissue/rotate-key 显式传 `--lan-ip 192.168.3.207`（commit `c89d6a8`），保留新 IP `192.168.3.208` 的 stale 断言；主体 204/0 工件保留引用并重跑同 workflow 得到本报告最终绿色 run。
- 旧 `5dc8389` 的 54/0 仅作历史输入；本报告不将其计入最终 main/PR head 通过证据。

## 最小修复

1. `run::install_pf` / `pf_runtime_active`：对 `pfctl -E` 与 `pfctl -s info` 合并捕获 stdout+stderr；anchor 健康要求存在真实 `pass`/`block` 规则，不以任意非空输出或 TUN/sing-box 代替 PF 证明。
2. `run::RealRecoveryOps::release_pf`：`pfctl -X` 返回 `token invalid` / `pf not enabled` 视为引用已释放（幂等收敛），其他错误仍失败可重试；避免 supervisor 已释放后 stop/start 永久失败。
3. CLI `gateway status` 与 Web/typed status 共用 `live_unhealthy`，`pf_active=false` 或缺省（旧 state）时 fail-closed 为 stale；不再出现 CLI 假 Running。
4. PF heartbeat 检测到 anchor/PF 失效时先终止仍存活的 sing-box 子进程，再执行网络恢复；避免 state 报 exited/recovery success 但 utun6 与子进程残留。
5. 根 CI 增加真实 pfctl 输出流探针、PF Enabled/anchor、profile handoff identity、heartbeat anchor 丢失恢复、stop/stop/start、supervisor kill -9 stale、外部 PF 引用保留、lease/进程清理、crates 测试、peer CLI 矩阵及脱敏白名单。

## 五层证据矩阵

| 项 | 验收内容 | 自动化 | 真实进程/CLI | root CI VM | 物理 Mac | 物理手机 | 证据/备注 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1.1 | 真实 start 到达 running（PF Status Enabled + anchor 有 pass 规则 + TUN + forwarding=1） | PASS（gateway::run tests） | N/A（SingBox 需 root，归 VM） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | Section D assert_running_healthy；e6abdf2 失败复现后修复 |
| 1.2 | status 真实报告 running/stopped/stale；旧 state 无 pf_active 证明时 fail-closed | PASS（live_unhealthy/legacy snapshot tests） | BLOCKED（旧二进制本地复现假 Running 路径；修复版归 VM） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | CLI status 与 Web/typed status 共用 live_unhealthy |
| 1.3 | stop 幂等：重复 stop rc=0；supervisor 已释放 PF token 后仍收敛 | PASS（gateway::run stop/recovery tests） | N/A（需 root） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | pf_release_failure_is_already_released + Section B/D |
| 1.4 | 先 stop 再 start（CLI 无 gateway restart 子命令）；stop→stop→start→stop | PASS（gateway::run tests） | N/A（需 root） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | Section D restart-after-stop/after-double-stop |
| 1.5 | sing-box/supervisor crash → exited/stale → stop 仅清理本实例 orphan | PASS（gateway::run/launchd tests） | N/A（需 root） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | Section A crash + Section D kill -9 supervisor stale stop |
| 1.6 | PROXYBOT_RECOVERY_FAIL=1 保留 recovery_failed + 注入错误；retry 收敛；重复 stop | PASS（gateway::run recovery tests） | N/A（需 root） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | Section B/C 注入失败与重试 |
| 1.7 | PF enable token 只释放自己的引用；外部 owner 保留，最后引用释放后恢复初始状态 | PASS（gateway::run PF tests） | N/A（需 root） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | Section E 外部 pfctl -E token；stderr token 解析修复 |
| 1.8 | stop 后 pf anchor/forwarding/utun/lease/state/进程清理；Lite 端口保持可用 | PASS（gateway::run/lease tests） | N/A（需 root） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | Section D check_clean_network/check_clean_processes_and_lease |
| 2.1 | host-wide lease 阻止双后端/并发 start；停止后可重获；跨 profile 状态隔离 | PASS（lease/transport/run tests） | BLOCKED（本机共享 lease 被其他执行线占用，未抢占） | PASS（root CI 52935206854 显示 lease held/free/singleton） | BLOCKED（物理 Mac 跨后端未执行） | N/A（控制面） | 跨 SingBox↔WireGuard 后端互斥由自动测试 + 历史 T02 覆盖 |
| 2.2 | 不同 profile 的 UID/data/CA/peer/state 不串用 | PASS（profile/peer/d5 tests） | PASS（peer CLI matrix 46/46） | PASS（root CI 52935206854 peer matrix + profile） | N/A（非 root CLI 已在真实进程层） | N/A（控制面） | 独立 state/profile 文件与权限 0600/0700 |
| 3.1 | 普通 SingBox 策略真值：TCP80/443 捕获，UDP/DNS direct+uninspected，--block-quic 仅 UDP443，counters 未知不造 0，pinning passthrough | PASS（transport/ui tests） | N/A（需 root） | PASS（root CI 52935206854 status policy 真实输出） | BLOCKED（物理 Mac 未执行） | BLOCKED（手机透明数据面属 T06/T15，未执行） | 真实手机数据面不冒充；见 gateway-release-acceptance-matrix |
| 3.2 | PF 路由真实生效：PF Enabled + anchor 规则，不再以 TUN/sing-box 健康假报 Running | PASS（pf tests） | N/A（需 root） | PASS（root CI 52935206854） | BLOCKED（物理 Mac 未执行） | N/A（控制面） | 修复 pfctl -E stderr token 解析后 root CI 真实 PF 证明 |
| 4.1 | 高级 WireGuard 策略：IPv4 TCP/80、/443 捕获与 typed handoff/confirmed 设备 | PASS（wireguard_runtime tests） | N/A（本轮未起 WG daemon 真进程） | N/A（root CI 不涉及 WG） | BLOCKED（物理 Mac 未执行） | BLOCKED（真机 WireGuard 客户端未执行） | 真实 loopback 握手/TCP/TLS/transparent 测试通过 |
| 4.2 | 高级 WireGuard 策略：DNS/53 relay uninspected；其他 UDP/QUIC443、非 80,443 TCP、IPv6 fail-closed blocked/counted | PASS（wireguard_runtime tests） | N/A（本轮未起 WG daemon 真进程） | N/A（root CI 不涉及 WG） | BLOCKED（物理 Mac 未执行） | BLOCKED（真机 WireGuard 客户端未执行） | unsupported_udp_quic_and_ipv6_are_dropped_and_counted 等 |
| 4.3 | --block-quic 对 WireGuard 被拒；策略 counts/health/freshness/快照一致 | PASS（transport/ui/doctor/runtime tests） | N/A（本轮未起 WG daemon 真进程） | N/A（root CI 不涉及 WG） | BLOCKED（物理 Mac 未执行） | BLOCKED（真机 WireGuard 客户端未执行） | wireguard_transport_is_opt_in_and_does_not_claim_block_quic 等 |
| 5.1 | peer list 只显示公开元数据、不泄设备 secret；add 一次性 stdout 交付 private key/config/QR | PASS（wireguard_peer/minimal tests） | PASS（peer CLI matrix 46/46） | PASS（root CI 52935206854 artifact） | N/A（非 root CLI 已在真实进程层） | N/A（主机侧） | terminal/SVG/none QR 模式；stdout only + warning |
| 5.2 | peer rename 只改显示名；revoke 立即失效且幂等；无 delete/裸 rotate；错误 ID 语义 | PASS（wireguard_peer tests） | PASS（peer CLI matrix 46/46） | PASS（root CI 52935206854 artifact） | N/A（非 root CLI 已在真实进程层） | N/A（主机侧） | 重复 revoke 幂等；revoked reissue 拒绝；未知 ID 明确报错 |
| 5.3 | peer reissue/rotate-key 生成新 device keypair、旧 device public key 立即失效并各自一次性交付 | PASS（wireguard_peer tests） | PASS（peer CLI matrix 46/46） | PASS（root CI 52935206854 artifact） | N/A（非 root CLI 已在真实进程层） | N/A（主机侧） | 旧 public key 从 state 移除；generation 递增 |
| 5.4 | peer rotate-server 轮换 server keypair、列出需 reissue 活动 peer；旧设备配置需 reissue；新配置嵌入新 server key | PASS（wireguard_peer tests） | PASS（peer CLI matrix 46/46） | PASS（root CI 52935206854 artifact） | N/A（非 root CLI 已在真实进程层） | N/A（主机侧） | rotate-server 输出不含 server private key |
| 5.5 | peer endpoint-hints 只提示 host-IP 变化；server-config 只用于隔离诊断且打印 server PRIVATE key | PASS（wireguard_peer tests） | PASS（peer CLI matrix 46/46） | PASS（root CI 52935206854 artifact） | N/A（非 root CLI 已在真实进程层） | N/A（主机侧） | hints 不改 state；server-config 输出仅内存捕获不落证据 |
| 5.6 | 一次性 device secret 不落日志/state/UI/evidence；state 0600/dir 0700；独立 profile 隔离 | PASS（wireguard_peer/d5/singbox_config tests） | PASS（peer CLI matrix 46/46：无 secret 入日志/report） | PASS（root CI 52935206854 脱敏工件 manifest/verify） | N/A（非 root CLI 已在真实进程层） | N/A（主机侧） | manifest 校验；secret_values_recorded=false |
| 6.1 | profile handoff identity：签名 token 校验为 gateway/tun_source_ip/inferred；伪造拒绝；--data-dir 绑定 | PASS（handoff/singbox_config/minimal tests） | PASS（本地 probe：旧二进制无环境绑定失败，显式 PROXYBOT_DATA_DIR 后 3/3 PASS） | PASS（root CI 52935206854 identity probe） | BLOCKED（物理 Mac 未执行） | BLOCKED（真实手机来源身份未执行） | PR #75 绑定 --data-dir；本轮 root CI 端到端验证 |
| 7.1 | 高级 WireGuard 真实客户端互通：导入一次性 config/QR、启用 VPN、真实握手与数据面策略 | N/A（软件模拟不等于物理设备） | N/A（非物理客户端） | N/A（root CI 无真机客户端） | BLOCKED（物理 Mac 客户端未执行） | BLOCKED（小米 9/WireGuard 客户端未执行） | 普通 Xiaomi 9 Wi-Fi-only 路径不作 VPN/静态网络修改 |
| 7.2 | 小米 9（f1a524f0）真实物理机普通 Wi‑Fi-only 透明网关数据面与来源身份 | N/A | N/A | N/A | BLOCKED（物理 Mac 未执行） | BLOCKED（未操作手机/ADB） | MIN-86 数据面可工作后由主代理/执行线在真机验收 |

### 分层计数

| 层级 | PASS | FAIL | BLOCKED/UNEXECUTED | N/A |
| --- | --- | --- | --- | --- |
| 自动化 | 22 | 0 | 0 | 2 |
| 真实进程/CLI | 8 | 0 | 2 | 14 |
| root CI VM | 19 | 0 | 0 | 5 |
| 物理 Mac | 0 | 0 | 17 | 7 |
| 物理手机 | 0 | 0 | 7 | 17 |
| **合计** | **49** | **0** | **26** | **45** |

- 矩阵项：24 项；含主机/CI PASS 证据的 22 项（FAIL 项 0）；带物理边界 BLOCKED 的项 15 项；仅物理边界 BLOCKED 的项 2 项。
- 结论：主机控制/恢复/互斥/普通 SingBox 策略真值/WireGuard 策略自动化/peer 管理/一次性 secret 与 profile handoff identity 在自动化、真实进程与 root CI VM 层通过；物理 Mac root 交互、Xiaomi 9 真机透明数据面与真机 WireGuard 客户端互通仍为 BLOCKED/UNEXECUTED，不冒充 PASS。

## 自动化与真实进程命令摘要

- `cargo test --locked --manifest-path crates/Cargo.toml`：在修复后 root CI job 中执行，合计 **280 passed / 0 failed / 7 ignored**（proxybot-engine 214 passed / 6 ignored，proxybot-core 14 passed；其余集成/文档测试 0 failed），结果见工件 `crates-test.log` 与证据摘要。
- 本地 `gateway::run::tests`：39 passed / 1 失败仅因本机 `/tmp/proxybot-gateway-backend.lease` 被其他执行线活跃 WireGuard 进程占用（`test lease: Busy { backend: WireGuard }`），未抢占本机设备/lease；新 PF/status 单元测试均通过。
- 本地 peer CLI 矩阵（隔离临时 state/profile，`--qr none/terminal/svg`）：46/46 PASS；`secret_values_recorded=false`、`device_private_keys_in_evidence=false`；一次性 device private key/config/QR 仅在内存校验，不落 state/日志/report/evidence。
- 本地 handoff identity 探针：旧二进制（954b49d 调试构建）在无 `PROXYBOT_DATA_DIR` 环境时 `--data-dir` 绑定失败（source_type=local_proxy），显式 `PROXYBOT_DATA_DIR` 时 3/3 PASS；修复后的 PR #75 代码在 root CI 中以 `start --data-dir` 绑定通过。
- 本地 artifact sanitizer 单测：9/9 PASS；新工件允许白名单含 `crates-test.log`、`wireguard-peer-matrix.log/json`、PF 探针日志。

## 仅能由物理设备完成的剩余步骤

1. **物理 Mac（非 CI VM）真实验收**：在物理 Mac 以管理员/root 运行修复后 release 工件对应的 `gateway-root-validation.sh`（外部未修改 GPL-3.0 sing-box v1.14.4），复核 PF Enabled+anchor、launchd start/stop/uninstall、sleep/wake、Wi‑Fi/CIDR 切换与 stop/restart；CI VM 通过不能替代物理 Mac。
2. **Xiaomi 9（`f1a524f0`）普通 Wi‑Fi-only 透明数据面**：在 MIN-86 数据面可工作后，由主代理/手机执行线用隔离 profile/端口启动修复版 release；手机保持普通 Wi‑Fi（静态 IP/网关/DNS 按既有 T06 场景），不安装 VPN、不改为异常网络；确认 TUN/pf 抓包、HTTP/HTTPS/WSS 与来源身份（`gateway`/`tun_source_ip`/`inferred`），完成 T06/T15 真实数据面验收。
3. **真机高级 WireGuard 客户端互通**：在明确的隔离高级设备上安装 WireGuard 客户端，使用 `proxybot gateway peer add/...` 一次性 stdout 交付 config/QR（不落日志/截图/证据），导入并启用 VPN，然后以 `gateway start --transport wireguard --wg-state ...` 验证握手、TCP80/443 捕获、DNS/53 relay、QUIC/其他 UDP/IPv6 fail-closed、rotate-server 后 reissue 与 stop 清理；不得在普通 Xiaomi 9 Wi‑Fi-only 路径上修改为 VPN。
4. **真机 peer/客户端清理与凭证轮换**：在真机验收后 revoke/reissue，确认旧 public key 不再握手、手机端移除 config/QR，且日志/工件/manifest 无一次性 secret。

## 建议的 Linear 状态

保持 **In Progress / High**（不标 Done）：主机/CI 可执行矩阵已收敛并有绿色 root CI 与脱敏工件，但物理 Mac 交互、Xiaomi 9 真机透明数据面与真机 WireGuard 客户端互通仍需在 MIN-86 数据面与隔离设备条件满足后由主代理/真机执行线补证。本执行不修改 Linear、不自行合并 PR #80。

