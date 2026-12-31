# MIN-85 / FULLTEST-T14 最终门禁只读盘点与准备（2026-12-31）

结论：**T14 仍为 Todo / BLOCKED，不得签收，不得写成清理完成。** 本文只记录隔离工作树内的
只读盘点、依赖图和门禁/模板准备；未切换手机、未操作 BiometricPrompt/PIN、未删除/移动真实
文件或证书、未停止其他执行线的进程、未使用 root、未本地 release 构建/打包/发布、未改 Linear。

- 盘点时刻：2026-12-31 16:13–16:21 +08:00（现场在活跃测试线进行中，会持续变化）
- 基线：`main@954b49d`；本轮分支在工作树 `dsh-e500fcc3-d1ea`
- 目标设备：Xiaomi 9 `f1a524f0`（`MI 9`，Android 11 / SDK 30）
- 主机 LAN：`192.168.3.207`
- 本地只读证据（不提交仓库）：
  `/private/tmp/proxybot-t14-<date>/`
  （`formal-profile-baseline.json`、`gate-report-full-readonly.json`、
  `gate-full-readonly.txt`、`gate-report-hostpreflight.json`、`gate-hostpreflight.txt`）

## 1. 只读现场（快照）

### 1.1 正在工作的其他执行线（**不得由 T14 误删/误停**）

盘点时观察到（PID/端口会变化，以现场为准）：

- **MIN-82 r10b WireGuard soak**：`cargo test ... gateway::wireguard_runtime::tests::r10b_detached_daemon_soak_with_resource_sampling`
  正在运行（`cargo`、`proxybot_engine-...` 测试进程、临时工件 `/private/tmp/proxybot-min82-fixed-artifact-<commit>/extract/proxybot`
  启动的 `proxybot start` 与 `proxybot gateway wireguard-daemon`）。
  隔离 profile 位于
  `$TMPDIR/proxybot-wg-r2-<pid>-<ts>-0/data`（含 `ca.key`、`history.sqlite`、
  `gateway-handoff.json`、`wireguard/peers.json`、`wireguard-daemon/state.json` 等敏感临时物）；
  其 WireGuard daemon 持有 `/tmp/proxybot-gateway-backend.lease`（115 字节记录），
  并在临时端口（多次快照中为 51761–51765、59920–59924 等）监听；
  另有 root 所有 `/etc/pf.anchors/com.proxybot`（mtime 2025-10-24 19:42，**早于本轮测试**）。
- 其他并行构建/测试：`cargo test -p proxybot-engine gateway::flow_collector`、
  `cargo test --manifest-path desktop/Cargo.toml real_engine_publishes_desktop_profile`，
  以及 GitHub Actions run 轮询/工件下载进程。
- 临时证据/探针目录：`/private/tmp/proxybot-dsh-d1-*`、
  `/private/tmp/proxybot-dsh-d12-*`、`/private/tmp/proxybot-t07-*`、
  `/private/tmp/proxybot-min82-*`、`/private/tmp/pb-lite-probe-*`，
  以及 `$TMPDIR/proxybot-wg-r2-*`、`$TMPDIR/proxybot-capture-direct-handoff-*`、
  `$TMPDIR/proxybot-store-har-window-62114.sqlite*`、`$TMPDIR/com.proxybot.desktop.savedState`。
  这些属于其他执行线的工作/证据，T14 不触碰；由其归属执行线在结束后按各自范围清理。

### 1.2 宿主资源与门禁预检结果

| 项目 | 只读观察 |
| --- | --- |
| 测试/构建进程 | 有（上述 min82 soak、flow_collector/desktop 测试、cargo/rustc、proxybot 运行时） |
| 默认/测试端口监听 | 有 proxybot 在临时端口监听（51761–51765、59920–59924 等快照）；无 8088/8089/8090/8899、18088/18089/18090/18899 监听 |
| Gateway lease / transition | `/tmp/proxybot-gateway-backend.lease` 115 字节且被 pid 持有（活跃线）；transition 0 字节 |
| `/etc/pf.anchors/com.proxybot` | **存在**，root:wheel 308B，mtime 2025-10-24 19:42（早于本轮；需最终 root 核实/处置，不能假设干净） |
| `/tmp/proxybot-gateway` 状态目录 | 盘点时不存在 |
| forwarding | `net.inet.ip.forwarding=0`、`net.inet6.ip6.forwarding=0`（PASS） |
| pf | 非 root `/dev/pf` Permission denied → **UNVERIFIED**，最终必须 root 复核 |
| launchd | 非 root/沙箱 `launchctl list` 失败；`~/Library/LaunchAgents`、`/Library/LaunchAgents`、`/Library/LaunchDaemons` 未发现 proxybot plist；最终必须 root 复核系统域 |
| 正式 profile lease | `profile.lock` 无 lsof 持有者；默认非阻塞 flock 探测通过（PASS） |
| Mac 联网 | 默认网关 `192.168.3.1`；`curl --noproxy '*' http/https example.com` 均 200（PASS） |

### 1.3 正式 profile（`~/Library/Application Support/ProxyBot`）

- 现有文件：`ca.key`（600）、`ca.pem`、`history.sqlite`、`history.sqlite-wal`（0 字节）、
  `history.sqlite-shm`（32768）、`profile.lock`（0/600）、`rules/rules.yaml`、
  `rules/passthrough.txt`；无 `gateway-handoff.json`、`profile.json`、`captures/`。
- **偏差**：存在 `quic-policy`（6 字节，内容 `direct`，**root:staff**，mtime 2026-12-31 15:53:23），
  不在本轮测试前/基线中。代码 `minimal/src/singbox_config.rs` 写 `data_dir/quic-policy`，
  表明某次 root Gateway 测试使用了正式 data-dir；最终门禁将其判为 unexpected/absent 残留而 BLOCKED。
  处置需机主/root 明确确认是否测试残留后再删除（勿把测试残留并入正式基线）。
- `history.sqlite-shm` mtime 2026-12-31 11:23:59（早先非隔离轮次已披露，不删除/重建用户 profile）；
  `history.sqlite-wal` 为 0；`ca.key`/`ca.pem`/`history.sqlite`/`rules/*` 的字节数、模式与
  SHA-256 已在本地 `/private/tmp/proxybot-t14-<date>/formal-profile-baseline.json`
  固化（**未把实际哈希/秘密提交到仓库**）。当前要求文件内容与模式与本地基线一致。

### 1.4 敏感临时数据（扫描只读；未删除）

门禁只读扫描（`/private/tmp` 与 `$TMPDIR` 的 proxybot/`pb-`/probe 命名空间及顶层敏感文件）
在快照中发现 **34 个敏感临时物**，包括：

- `$TMPDIR/proxybot-wg-r2-*/data/ca.key`、`history.sqlite` / `-wal` / `-shm`、
  `gateway-handoff.json`、`wireguard/peers.json`、`wireguard-daemon/state.json`、`daemon.log`
  （活跃 soak 与已结束轮次残留）；`$TMPDIR/proxybot-wg-r2-62114-.../peers.json`；
- `$TMPDIR/proxybot-capture-direct-handoff-*.sqlite-wal/-shm`（多个历史轮次原始 DB 片段）；
- `$TMPDIR/proxybot-store-har-window-62114.sqlite` 及 sidecar（原始 DB）；
- `/private/tmp/pb-d12-bundle-*`、`pb-d12-busy-*`、`pb-d12-status-*`、
  `pb-lite-probe-*` 下的 `profile/ca.key`、`profile/history.sqlite`（其他执行线活跃/证据）。
- 另扫描到 401 个非敏感 residue 条目（sanitized/探针日志、截图、空目录、savedState 等）。

门禁只列路径/大小/mtime，不读取或输出内容、哈希、私钥/数据库；不删除任何条目。
最终必须等所有执行线结束并由归属方清理其已知敏感临时 profile/data-dir 后才能 PASS。

### 1.5 Xiaomi 9 当前状态（只读 ADB，不改网络/信任）

| 项目 | 只读观察 |
| --- | --- |
| 设备 | `f1a524f0` 在线；`MI 9`、Android `11` |
| 全局代理 | `settings get global http_proxy` = `null`；`always_on_vpn_app` = `null`（PASS） |
| Wi-Fi | 已连接（SSID 记录在本地门禁 JSON；本文不展开）；`IP assignment: DHCP`；`Proxy settings: NONE`；活动 LinkProperties 无 HttpProxy |
| **旧代理缓存** | Wi-Fi 保存配置仍有 `HTTP proxy: [192.168.3.207] 18388 xl=` 字段（FAIL；需标准 UI/正常重启清除并复核） |
| 保存的静态模板 | `Static configuration: IP ... Gateway 192.168.3.207 DNS ...`；当前 `IP assignment: DHCP`，不作为活动配置；门禁记录 note，机主需在 UI 确认 IP 设置为 DHCP/自动 |
| 活动网络 | 默认路由/网关 `192.168.3.1`、DNS `192.168.3.1`、DHCP Server `192.168.3.1`；`VALIDATED`、`NOT_VPN`；无 VPN agent/transport（PASS） |
| 手机下载物 | `/sdcard/Download` 仍有 `proxybot-ca.crt`（660B，15:01）、`proxybot-ca (1).crt`（660B，14:51）、`proxybot-phone-mi9-ca.crt`（579B，12-26 旧文件）→ 3 个待清（FAIL） |
| 用户 CA 计数 | 非 root ADB 无法读 `/data/misc/user/.../cacerts-added`（Permission denied）；需机主通过标准 UI 清点/移除并填写 attestation。不得因旧记录假定仍为两条或已清空 |
| 正常联网 | 系统 VALIDATED；Chrome 实际打开 example.com 需机主亲自确认并填 attestation |

结论：手机当前**未恢复最终状态**（旧代理缓存字段 + 3 个 proxybot 下载物 + 用户 CA 未复核）。

## 2. 最终门禁依赖图（MIN-71 → T14）

```
MIN-71 总纲 (In Progress)
├── T01 MIN-72  Done
├── T02 MIN-73  Done
├── T03 MIN-74  Done
├── T04 MIN-75  Done
├── T05 MIN-76  Done（Linear 2026-12-31 07:09Z 快照；总账仍需最终证据）
├── T06 MIN-77  In Progress  ──┐
├── T07 MIN-78  In Progress  ──┤
├── T08 MIN-79  Done           │  全部必须真正 Done；
├── T09 MIN-80  Done           │  所有物理/实机/特权测试结束后
├── T10 MIN-81  In Progress  ──┤  才可进入 T14 最终门禁
├── T11 MIN-82  In Progress  ──┤
├── T12 MIN-83  Done           │
├── T13 MIN-84  In Progress  ──┤
├── T15 MIN-86  In Progress  ──┘
├── MIN-68 设备矩阵 In Progress（阻塞 T14）
└── T14 MIN-85  Todo（本门禁；前置全 Done 且现场全恢复后，由 Codex/机主签收）
```

- 依赖账本快照：`docs/status/2026-12-31-t14-dependency-ledger.json`
  （2026-12-31T08:14Z Linear 只读快照；`all_required_done=false`；不是签收）。
- 门禁 `--deps` 默认要求：MIN-68、MIN-71、MIN-77、MIN-78、MIN-81、MIN-82、MIN-84、MIN-86
  全部 `Done` 且有证据，且账本 `all_required_done=true` 与计算一致；Codex 主代理维护最终账本。
- 盘点时 LINEAR 实际状态（只读，未改）：MIN-72/73/74/75/76/79/80/83 Done；
  MIN-68/71/77/78/81/82/84/86 In Progress；MIN-85 Todo。

## 3. 真正最终阶段需执行的有序动作（所有前置完成后）

> 顺序：先冻结并等所有执行线结束 → 各归属方自停/自清 → root 复核宿主 → 机主标准 UI
> 恢复手机 → 门禁完整 PASS → 脱敏证据/MANIFEST → 回写 MIN-71/MIN-85 后才标 T14 Done。
> T14 不停止其他执行线的进程、不删其他执行线的证据。

1. **冻结新测试**：确认 T05/T06/T07/T10/T11/T13/T15 等全部物理/特权测试已结束，无新测试/构建
   启动；所有其他执行线收尾（不 kill 它们的进程）。
2. **各执行线自行停止**：正常退出 Desktop Rune、Lite/Web、Gateway SingBox supervisor、
   WireGuard daemon 与后代；仅卸载本次测试安装的 LaunchDaemon/服务；等待端口/lease/pf 释放。
3. **宿主清理（归属方）**：各自删除本次已知临时 profile/data-dir（ca.key、history、peers 私钥/state、
   handoff/QR/一次性配置）、临时导出/HTML/截图敏感内容；脱敏并重算 MANIFEST。
   处置 root 所有的 `/etc/pf.anchors/com.proxybot`（须 root 先确认无活动 Gateway/非真实用户使用，
   核对 pf 规则与文件内容后，仅在最终门禁阶段按批准方式移除；不要把它当成 10 月旧文件而忽略）；
   处置正式 profile 中 root 所有的 `quic-policy`（确认测试残留还是产品真实配置；不得盲目删除或并入基线）。
   不删/不重建正式 profile、不删除 `history.sqlite-shm`、保留披露。
4. **root 最终门禁**：用 `sudo` 运行 `scripts/t14-final-gate/t14_final_gate.py`（不带 `--host-only`，
   提供本地 baseline、owner attestation、依赖账本、serial、host LAN IP），要求退出码 0 / overall PASS；
   保存本地 JSON 报告；非 root 或任何 UNVERIFIED 都不算 PASS。
5. **机主标准 UI 恢复（手机）**：见第 4 节；完成后填写 owner attestation 并生成脱敏截图哈希。
6. **证据与账本**：最终报告按 `scripts/t14-final-gate/templates/final-report.template.md` 填写；
   证据脱敏后按 `templates/MANIFEST.sha256.template` 生成 `MANIFEST.sha256` 并
   `shasum -a 256 -c MANIFEST.sha256` 验证；Codex 更新依赖账本（所有前置 Done+证据，
   `all_required_done=true`）并回写 MIN-71/MIN-85。
7. **签收判定**：仅当上述全部完成且门禁 PASS，才由 Codex/机主把 T14 标 Done；任何一项残留
   则保持 Todo 并写清阻塞项。不得把“准备完成/脚本通过单元测试”写成“清理完成/T14 Done”。

## 4. 必须由机主亲自完成的步骤（自动化不触碰 BiometricPrompt/PIN）

1. 机主本人解锁手机；任何 BiometricPrompt/PIN/生物确认由机主亲手完成，不记录、不转述、不自动化。
2. 设置 → WLAN → 当前网络详情 → 代理=无；IP 设置=DHCP/自动（若显示静态，改回 DHCP，
   确保 IP/路由器网关/DNS 都自动）→ 保存。
3. 若仍有旧代理缓存（本快照 `HTTP proxy: [192.168.3.207] 18388 xl=`）：正常重启一次，
   重启后重新确认代理=无、IP=DHCP、活动网络正常；在 attestation 中记录 `normal_reboot_performed`。
4. 设置 → 更多连接/VPN：确认无测试 VPN/WireGuard 开启；`always_on_vpn_app=null`。
5. 设置 → 密码与安全（或“更多安全设置”）→ 系统安全/加密与凭据 → **信任的凭据 → 用户**：
   先重新清点实际条目数（不假定仍是两条），**仅**逐条移除名称为 `ProxyBot Local CA` 的测试条目；
   保留 `ProxyPin CA`、`Charles Proxy CA` 及其他用户证书；确认无关用户 CA 总数前后不变；
   记录前后计数并保存脱敏截图（只显示 ProxyBot 条目/计数，不显示无关证书详情）。
6. 文件管理/浏览器下载目录：删除 `proxybot-ca.crt`、`proxybot-ca (1).crt`、
   `proxybot-phone-mi9-ca.crt` 及任何测试 HTML/配置/截图临时文件；保留个人文件。
7. Chrome 打开 `https://example.com/`（或 `http://example.com/`）确认正常加载，
   无需代理密码、无证书警告；确认代理 Off 且 Gateway 停止后 ProxyBot 不再产生新流量记录。
8. 按 `scripts/t14-final-gate/templates/owner-attestation.template.json` 填写机主证明，
   附 4 张脱敏截图绝对路径与 SHA-256（CA 前/后、Wi-Fi 详情、下载清空）并 `owner_confirmed=true`。
   证明文件与截图保存在仓库外/脱敏证据目录（不得含 PIN、无关证书详情、cookie、真实流量、私钥）。

## 5. 风险与未决事项

- **其他执行线仍在活动**：当前进程/监听/lease/临时 profile 造成门禁 BLOCKED；必须等其收尾，
  严禁 T14 误删/误停。min82 soak 临时 profile 含 `gateway-handoff.json` 与 `peers.json` 等敏感物。
- **root 处置的两处残留**：`/etc/pf.anchors/com.proxybot`（mtime 2025-10-24，早于本轮）与
  正式 profile 的 `quic-policy`（root 所有，2026-12-31 15:53，产品代码也会在真实 Gateway 配置时写入）。
  两者都需 root/机主确认后再处理；门禁当前因此 BLOCKED。
- **pf/launchd/root 进程可见性**：非 root 无法读取 `/dev/pf`、看不到 root 监听/进程与系统
  launchd 域；最终门禁必须 root 运行（需要交互 sudo；本准备未使用 root）。
- **手机旧代理缓存**：MIUI 保存网络仍残留旧 `HTTP proxy:` 字段；需标准 UI 正常重启后复核；
  活动 LinkProperties 当前无 HttpProxy、DHCP、VALIDATED，但不能因此忽略缓存字段。
- **用户 CA 计数不可由 ADB 读取**：必须机主 UI 清点/移除并 attestation；历史两条重复 CA 只是
  旧现场，须重新核对实际数量。不得用 ADB/root 改信任配置。
- **正式 profile 披露**：早先非隔离轮次触碰 `history.sqlite-shm` mtime（11:23），已披露；
  不得删除/重建用户 profile。基线哈希只存本地，不提交仓库。
- **证据脱敏**：`/private/tmp/proxybot-dsh-*` 等证据含探针日志/截图；各归属方须先脱敏再重算
  MANIFEST；T14 不自作主张删除。禁止提交 `ca.key`/原始 DB/HAR/pcap/私钥/ PIN/cookie/真实流量。
- **门禁局限**：无法验证截图内容确实脱敏、无法读取手机用户 CA 存储、无法替代 Linear 状态；
  `--host-only` 永远不算签收；默认扫描只覆盖 `/private/tmp`、`$TMPDIR`（可用 `--scan-root` 补充）。
