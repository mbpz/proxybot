# T14 final gate (`t14_final_gate.py`)

MIN-85 / FULLTEST-T14 的最终恢复与签收**可重复只读门禁**。它只读取宿主/手机状态并收集
证据；不停止进程、不删除文件、不改手机网络/信任、不改 Linear、不自行把 T14 标 Done。
任何缺失工具、权限不足、证明缺失、输出不确定或残留都判为 **FAIL/BLOCKED**（fail-closed）。

## 文件

- `t14_final_gate.py`：门禁主脚本（Python 3 标准库；macOS）。
- `test_t14_final_gate.py`：20 个单元测试（注入假命令/FakeRunner 与临时目录，无真实副作用）。
- `baseline.template.json`：正式 profile 基线占位模板（真实基线生成后存仓库外，勿提交）。
- `templates/owner-attestation.template.json`：机主标准 UI 操作证明模板。
- `templates/dependency-ledger.template.json`：MIN-71/T14 依赖账本占位模板。
- `templates/final-report.template.md`：最终报告预写模板（含“未满足即不得签收”规则）。
- `templates/MANIFEST.sha256.template`：脱敏证据 MANIFEST 模板与禁用内容说明。

当前 Linear 状态只读快照账本：`docs/status/2026-12-31-t14-dependency-ledger.json`
（Codex 主代理维护最终版；快照本身 `all_required_done=false`，不是签收）。

## 使用

所有基线/证明/报告都应放在**仓库外**的本地证据目录（例如
`/private/tmp/proxybot-t14-<date>/`），不得把实际 `ca.key`/history 哈希、截图、PIN 或秘密
提交到仓库。

```bash
# 1) 测试前/可信状态：只在正式 profile 未被测试触碰时生成一次基线
python3 scripts/t14-final-gate/t14_final_gate.py \
  --profile-dir "$HOME/Library/Application Support/ProxyBot" \
  --capture-baseline /private/tmp/proxybot-t14-<date>/formal-profile-baseline.json

# 2) 预检（非 root 也可运行；会因非 root 不可验证项而 BLOCKED，不是签收）
python3 scripts/t14-final-gate/t14_final_gate.py \
  --profile-dir "$HOME/Library/Application Support/ProxyBot" \
  --baseline /private/tmp/proxybot-t14-<date>/formal-profile-baseline.json \
  --host-lan-ip 192.168.3.207 \
  --host-only

# 3) 真正最终门禁：所有实机/特权测试结束且其他执行线停止后，用 root 完整运行
sudo python3 scripts/t14-final-gate/t14_final_gate.py \
  --profile-dir "/Users/<user>/Library/Application Support/ProxyBot" \
  --baseline /private/tmp/proxybot-t14-<date>/formal-profile-baseline.json \
  --attestation /private/tmp/proxybot-t14-<date>/owner-attestation.json \
  --deps docs/status/2026-12-31-t14-dependency-ledger.json \
  --serial f1a524f0 \
  --host-lan-ip 192.168.3.207 \
  --json-out /private/tmp/proxybot-t14-<date>/gate-final.json

# 4) 单元测试（允许的轻量本地检查）
python3 -m unittest discover -s scripts/t14-final-gate -p 'test_*.py'
```

退出码：`0` = 全部门禁检查 PASS（仍只是“可进入人工签收”，脚本绝不改 Linear）；
`2` = BLOCKED；`64` = 用法/基线采集错误。

## 强制检查项（全部必须 PASS）

1. `processes`：无 proxybot / ProxyBot.app / sing-box / wg / wireguard / cargo / rustc 进程；
   非 root 无法看到 root 所有的进程 → UNVERIFIED。
2. `listeners`：无默认与测试端口（8088/8089/8090/8899、18088–19899 测试段）监听；
   任意端口上由 proxybot/sing-box/wireguard 持有的 TCP/UDP 监听也算失败；
   无 `/etc/pf.anchors/com.proxybot`、`/tmp/proxybot-gateway` 状态目录；
   `/tmp/proxybot-gateway-backend.lease` 必须为空（0 字节）且无持有者；transition 无持有者；
   非 root 的 lsof 不可见 root 监听 → UNVERIFIED。
3. `profile_lease`：正式 `profile.lock` 无 lsof 持有者，并执行非阻塞 `flock` 探测释放
   （默认执行；`--no-probe-lease` 会直接 BLOCKED）。
4. `forwarding`：`net.inet.ip.forwarding=0` 且 `net.inet6.ip6.forwarding=0`。
5. `pf`：必须 root 可读 `pfctl`；无 ProxyBot anchors/规则/anchor 文件/状态目录；
   非 root 直接 UNVERIFIED。
6. `launchd`：无 proxybot job/plist；必须 root 验证系统域。
7. `formal_profile`：`ca.key`/`ca.pem`/`history.sqlite`/`rules/*` 的字节数、SHA-256、模式必须
   与可信基线一致；`history.sqlite-wal`、`profile.lock` 为 0 字节；`history.sqlite-shm` 允许为
   临时 sidecar（不固定哈希）；`gateway-handoff.json`、`profile.json`、`quic-policy`、`captures`
   必须不存在；正式 profile 中出现任何基线外文件（例如 root Gateway 测试写入的 `quic-policy`）
   即 BLOCKED。
8. `temp_sensitive`：扫描 `/private/tmp` 与 `$TMPDIR` 中 proxybot/`pb-`/probe 命名空间及
   顶层敏感文件；出现 `ca.key`、`history.sqlite*`、`*.sqlite*`、`peers.json`、
   `gateway-handoff.json`、`*.pcap`/`*.har`/`*.key` 等即 BLOCKED；只列路径/大小/mtime，
   不读取/输出内容、哈希或秘密。非敏感证据/截图/日志为 residue（记录、非秘密阻塞项）。
   扫描不进入无关 macOS 应用 `TemporaryItems` 目录，避免隐私与 TCC 噪声。
9. `host_network`：Mac 有正确默认网关，`http://example.com` 与 `https://example.com`
   在无代理下返回 200。
10. `phone_state`：通过只读 `adb -s <serial>` 检查：设备在线；`http_proxy=null`；
    `always_on_vpn_app=null`；Wi-Fi 已连接；当前保存网络 `IP assignment: DHCP`、
    `Proxy settings: NONE`，且无残留 `HTTP proxy:` 旧缓存字段；活动 Wi-Fi
    `VALIDATED`、`NOT_VPN`，默认网关/DNS/DHCP Server 一致且不是主机 LAN IP；
    无 VPN NetworkAgentInfo/Transport；`/sdcard/Download` 无任何 proxybot 文件，且共享存储前
    三层目录不存在 `proxybot*`/`pb-*` 测试工件（覆盖根目录遗留的 UIAutomator XML 等非下载文件）。
    不自动化任何 UI/弹窗/`BiometricPrompt`，不用 ADB 改网络/信任。
11. `owner_attestation`：机主证明 JSON schema、serial、owner_confirmed、
    evidence_sanitized、no_secrets_included；用户 CA 清理后 ProxyBot Local CA=0、
    无关用户 CA 前后计数不变；Wi-Fi UI proxy=none、ip_settings=DHCP、记录是否正常重启；
    Chrome 打开 example.com 成功且无代理密码/警告；下载物已清；4 张脱敏截图文件存在且
    SHA-256 匹配。图片内容本身不由脚本验证。
12. `dependencies`：MIN-71/T14 依赖账本 schema/更新人/时间；基线要求的 issue
    （MIN-68、MIN-77、MIN-78、MIN-81、MIN-82、MIN-84、MIN-86）与账本中
    `blocks_t14=true` 的项必须全部 `status=Done` 且有证据；`all_required_done=true`
    必须与计算一致。**MIN-71 是父级总纲账本，应在 T14 签收之后收口，不是本 gate 的前置依赖**；
    它应保持 `blocks_t14=false`，不得为了通过门禁提前把 MIN-71 标 Done。为兼容旧 baseline
    或旧依赖账本，即使其中仍包含 MIN-71，gate 也忽略该父级条目作为前置依赖。

## 限制与边界

- 门禁不读取手机用户 CA 存储（Android 11 非 root 不可读），也不应绕过：CA 条目计数/移除由
  机主通过标准设置 UI 完成并填写 attestation；脚本只校验证明与截图哈希。
- 门禁不判断截图是否真正脱敏；操作者必须遵守模板中的禁止内容（PIN、无关证书详情、cookie、
  真实流量、私钥、原始 DB、HAR/pcap）。
- 门禁不是 Linear 写入器；“整体 PASS”只代表满足人工签收条件，T14 Done 由主代理/机主在完成
  最终报告、脱敏 MANIFEST、回写 MIN-71/MIN-85 后决定。
- 默认扫描只覆盖 `/private/tmp`、`$TMPDIR`；如有其他临时位置用 `--scan-root` 补充。
- 预检 `--host-only` 永远不是签收；最终必须不带 `--host-only` 以 root 运行并取得退出码 0。
