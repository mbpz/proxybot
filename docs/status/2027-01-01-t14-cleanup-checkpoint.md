# T14 / MIN-85 清理检查点与 host-only 预检（2027-01-01）

本报告记录 MIN-77 真机测试结束后的宿主/手机清理事实与新的只读预检结果，**不是 T14 签收，MIN-85 仍 BLOCKED**。

## 1. 已完成的清理（机主/监督执行，本线只读核对）

- 产品 `gateway stop` 成功：`gateway: stopped`、`recovery: success`、`PF Status: Disabled`、生产 anchor 无规则、ProxyBot `utun7` 移除、系统原 `utun6` 保留、`forwarding4=0 forwarding6=0`、无 supervisor/sing-box 进程（[MIN-77 恢复证据](evidence/min77-gateway-20261231/gateway-stop-recovery.txt)）。
- Lite 隔离服务 pid 82469 SIGTERM 停止；端口 8088/8089/8090/8899/18888 均无监听；本轮隔离 profile `/private/tmp/proxybot-min77-run-20261231` 与 CI 解包目录 `/private/tmp/min77-artifact-618f500` 删除，无临时测试进程。
- 手机 `f1a524f0`：Wi‑Fi 标准 UI 恢复 DHCP、HTTP 代理=无、VPN 关；已删除本轮唯一 `ProxyBot Local CA`（用户证书列表为空）与 `/sdcard/Download/proxybot-ca.crt`；正常重启后 `validatedInternetAccess trusted`、DHCP、`Proxy settings: NONE`、`global http_proxy/always_on_vpn_app=null`，旧保存配置 HTTP proxy 缓存字段不再出现；Chrome 直连 `https://example.com/?post_reboot_final=1` 正常。
- 机主执行 root cleanup：`/tmp/proxybot-gateway`（含本轮两个实例日志/stopped state）、`/tmp/proxybot-gateway-backend.lease`、`/tmp/proxybot-gateway-backend.transition` 与正式 profile 的 `quic-policy` 均移除；监督独立复核这些路径全部 absent。`quic-policy` 是已修复产品 bug（PR #102 已合并）写入的测试残留，不是用户数据。
- 临时 cargo 缓存 `/private/tmp/proxybot-cargo-home`（无进程使用，曾导致 T14 扫描深度上限）已删除；不改动仓库内脱敏证据。

## 2. 2027-01-01 host-only 预检

命令（只读，非 root；正式 profile 基线位于仓库外 `/private/tmp/proxybot-t14-d15-20261231/formal-profile-baseline.json`）：

```bash
python3 scripts/t14-final-gate/t14_final_gate.py \
  --profile-dir "$HOME/Library/Application Support/ProxyBot" \
  --baseline /private/tmp/proxybot-t14-d15-20261231/formal-profile-baseline.json \
  --host-lan-ip 192.168.3.207 --host-only \
  --json-out /private/tmp/proxybot-t14-dsh-20261231/gate-hostpreflight-after-cleanup.json
```

结果：`rc=2`，`overall=BLOCKED`，`eligible_for_manual_signoff=false`、`t14_done_by_gate=false`。逐项：

| 检查 | 结果 | 说明 |
| --- | --- | --- |
| `processes` | BLOCKED/UNVERIFIED | 非 root 看不到 root-owned ProxyBot/Gateway 进程；不能用非 root 结果证明不存在 |
| `listeners` | BLOCKED/UNVERIFIED | 非 root lsof 看不到 root-owned listeners；端口探测本身未发现禁用端口监听 |
| `profile_lease` | **PASS** | 正式 profile lease released |
| `forwarding` | **PASS** | IPv4/IPv6 forwarding 均为 0 |
| `pf` | BLOCKED/UNVERIFIED | 非 root 无法读 `/dev/pf` 证明 anchors unloaded |
| `launchd` | BLOCKED/UNVERIFIED | 非 root `launchctl list` 无法证明 system LaunchDaemon 状态 |
| `formal_profile` | **PASS** | 必需文件哈希/模式匹配基线，无基线外恢复/测试残留；`quic-policy` 已消除 |
| `temp_sensitive` | **PASS（清理后复跑）** | 首次预检发现 71 个敏感临时 artifact（详见 §3）；清理已完成执行线的临时测试目录后复跑，`sensitive=0`、`formal_profile=PASS`，仅余非敏感日志/目录 residue（3518 项，不阻塞） |
| `host_network` | **PASS** | 主机默认网关与 example.com HTTP/HTTPS 正常 |
| `phone_state` | BLOCKED（host-only） | 本次只跑 host-only，未做最终手机检查 |
| `owner_attestation` | BLOCKED | 缺 `--attestation`（用户 CA 移除/Wi‑Fi UI 恢复/浏览器加载/截图哈希需机主 attestation） |
| `dependencies` | BLOCKED | 缺 `--deps` 依赖账本；当前 Linear 仍剩 MIN-86/MIN-85/MIN-71，尚未全部 Done |

### 2.1 非 root 完整门禁的手机检查（不带 `--host-only`）

同基线、同清理后的现场，另运行一次不带 `--host-only` 的非 root gate（输出 `gate-nonroot-phone-check.json/.txt`）：

- `phone_state`: **PASS** — `connected_ssid=HUWEI-G10Q0L`、`wifi_ip_assignment=DHCP`、`wifi_proxy_settings=NONE`、`wifi_capabilities_ok=true`、`active_default_gateway=192.168.3.1`、`download_proxybot_files=[]`、`global_http_proxy=null`、`always_on_vpn_app=null`。它验证了恢复后的手机网络/代理/VPN/下载物状态；用户证书列表仍只能由机主通过标准 UI 清点并以 attestation 证明（ADB 无 root 不可读）。
- `formal_profile`、`temp_sensitive` 仍 **PASS**；`owner_attestation` 与 `dependencies` 仍缺参数；非 root 的进程/监听/PF/launchd 仍为 UNVERIFIED，最终需要 root 完整运行。
- 非 root 结果 `rc=2` / `BLOCKED`，不构成签收；只在人工签收前确认手机状态一项已就绪。

## 3. 临时敏感残留的清理（已完成）

首次预检 `temp_sensitive` 列出 71 项敏感文件，按位置分类：

- `/private/tmp/proxybot-t07-d14-20261231`（18 项）：MIN-78/T07 完成线的临时 handoff profile（`ca.key`/`history.sqlite`/`gateway-handoff.json`/WireGuard `peers.json`）与 root artifact 解包日志。T07 已 Done 且仓库内报告/脱敏证据完整；已删除，未复制私钥/原始 DB 进仓库。
- `/var/folders/r_/37rc0_zx013_2r7ttv6y34qw0000gn/T/`（40 项）：ProxyBot 单测临时 `proxybot-capture-direct-handoff-*.sqlite-shm/-wal`、`proxybot-store-har-window-*.sqlite*`、`proxybot-wg-r2-*`（含 `ca.key`/history/peers/daemon.log）。为已结束单测残留；已确认无 cargo/ProxyBot/sing-box 进程后删除。
- `/private/tmp/proxybot-dsh-d1-850eba2`（1 项）：早期 D1 shared-profile 线的 `recovery-handoff-identity.log`（Gate 视作 sensitive 名称；仓库内 MIN-92 脱敏证据仍在）；已删除临时目录。
- `/private/tmp/proxybot-winapi-rs-prov`（12 项）：cargo `winapi` 提供的 `credential` 相关 `.def/.a` 文件（Gate 按文件名/后缀误报为敏感）；临时依赖源缓存，无活跃构建；已删除。

这些临时资产已由本线确认无活跃进程后删除，仓库内脱敏证据、正式 profile/CA 未被触碰。清理后重新执行同样的 host-only 预检：`rc=2` 仍因非 root 不可验证（进程/监听/PF/launchd）、host-only 手机检查跳过、缺机主 attestation/截图与依赖账本而 BLOCKED；`formal_profile`、`temp_sensitive`、`profile_lease`、`forwarding`、`host_network` 均 PASS。

## 4. 剩余步骤（不冒充 PASS）

1. ~~清理临时敏感残留~~（已完成；`temp_sensitive` 复跑 PASS）。
2. ~~MIN-86 剩余 M1 工作~~（已完成：监督于 2027-01-01 按 M1 将 MIN-86 置 Done；PR #107/#109 证据与 main/PR root 记录见 [MIN-86 收敛报告](2027-01-01-min86-t15-m1-convergence.md)；UNEXECUTED 环境边界不写 PASS）。
3. 依赖账本已由监督 PR #111 更新为 `all_required_done=true`（MIN-86 Done、MIN-71 保持 In Progress 且不阻塞 T14，PR #110 修复父级循环依赖）；**仅剩机主在标准 UI 完成最终检查与 attestation/截图（用户 CA 列表为空、Wi‑Fi DHCP/proxy NONE、Chrome example.com 正常、下载物清理），证据放仓库外。这是当前明确外部 BLOCKED 项，本线不伪造/代签。**
4. 机主在非沙箱终端执行 root 完整 `t14_final_gate.py`（带 `--attestation --deps --serial f1a524f0 --host-lan-ip 192.168.3.207`），只有 rc=0 且证据可审计后，监督层才可签收 MIN-85/T14 并收口 MIN-71。

## 5. 2027-01-01 后续账本与门禁更新

- **PR #110（merge `0f4e2bd`）已修复父级循环依赖**：T14 gate 的 `DEFAULT_REQUIRED_ISSUES` 不再包含 MIN-71（它是应在 T14 之后收口的总纲）；模板与当前账本将其 `blocks_t14` 设为 `false`；新增回归测试证明 MIN-71 保持 In Progress 时，只要真实前置项 Done 且证据非空，依赖检查可通过（18 个 gate 单测通过）。
- **监督 PR #111（merge `d472eb4`）更新依赖账本**：`all_required_done=true`，MIN-68/77/78/81/82/84/86 均 Done 且有证据；MIN-71 保持 In Progress、`blocks_t14=false`；MIN-86 由监督于 2027-01-01 按已批准 M1 签收 Done。
- **MIN-86 最终证据**：PR #107 收敛报告与 PR #109 IPv4 ICMP 探针合并；PR #109 最终 head `846d5c4` root `53075650377` 为 `PASS=280/FAIL=0`。main `d472eb4` 直接 root run `53097979622` 已 **success**：`PASS=280/FAIL=0`、`TEST COMPLETE 22/0`、`VALIDATION_RESULT PASS`、`exported_files=97`、`recorded_pass_lines=305`、`recorded_fail_lines=0`。
- **T14 仍为外部 BLOCKED**：机主 attestation 与 4 张脱敏截图（用户 CA before/after、Wi‑Fi DHCP/代理无、下载物清理）尚未提供；本线不伪造、不代签。清理与只读项已 PASS：正式 profile/lease/forwarding/temp_sensitive/host_network、非 root 完整门禁 `phone_state=PASS`；剩余 root-only 检查（进程/监听/PF/launchd）与依赖账本已就绪，只待机主材料后由 root 完整执行 `t14_final_gate.py`。
