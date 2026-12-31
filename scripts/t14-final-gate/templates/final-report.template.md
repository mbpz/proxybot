# MIN-85 / FULLTEST-T14 最终恢复与签收报告（模板）

> **未满足即不得签收规则**：本模板只是预写格式。只要任一强制门禁检查为 FAIL/UNVERIFIED、
> 任一 MIN-71/T14 前置 issue 不是 Done、手机恢复/机主标准 UI 证明缺失、敏感临时数据未清、
> 或最终门禁未以 root 完整运行并整体 PASS，**不得**把 T14 标 Done，**不得**把准备完成写成
> 清理完成或最终签收。线性状态由 Codex/机主决定，门禁脚本本身不改 Linear。

## 1. 基本信息

- 日期（本地时区）：
- 执行者/角色：
- 目标设备：Xiaomi 9（`cepheus`），serial `f1a524f0`，Android 11
- 主机：macOS，LAN IPv4：
- 最终代码基线 commit：
- 门禁脚本 commit：`scripts/t14-final-gate/t14_final_gate.py`
- 依赖账本：`<ledger path>`（更新时刻 / 更新者）：
- 最终门禁 JSON 报告：`<local path>`（不提交到仓库）
- 结论：`TODO / BLOCKED` 或 `ELIGIBLE_FOR_MANUAL_SIGNOFF`（仅当全部满足；仍由 Codex/机主签收）

## 2. 前置条件与依赖账本（MIN-71）

- [ ] 所有物理/实机与特权测试已真正结束，无其他执行线仍在运行测试/构建。
- [ ] MIN-68 / MIN-71 / MIN-77 / MIN-78 / MIN-81 / MIN-82 / MIN-84 / MIN-86 全部 Done 且有证据。
- [ ] 其他 FULLTEST 项状态与证据已在 MIN-71 总账登记。
- [ ] 依赖账本 `all_required_done=true` 且与 Linear 一致。

| Issue | 现状（Linear） | 最终证据链接/commit | blocks T14 |
| --- | --- | --- | --- |
| MIN-68 |  |  | yes |
| MIN-71 |  |  | yes |
| MIN-77 |  |  | yes |
| MIN-78 |  |  | yes |
| MIN-81 |  |  | yes |
| MIN-82 |  |  | yes |
| MIN-84 |  |  | yes |
| MIN-86 |  |  | yes |
| MIN-76 |  |  | no（Done 仍需在总账有证据） |

## 3. 宿主恢复与最终门禁（root 完整运行）

- 最终门禁命令（以实际为准，切勿记录 sudo 密码）：

```bash
sudo python3 scripts/t14-final-gate/t14_final_gate.py \
  --profile-dir "/Users/<user>/Library/Application Support/ProxyBot" \
  --baseline "<local pre-test baseline JSON>" \
  --attestation "<owner attestation JSON>" \
  --deps "<MIN-71 ledger JSON>" \
  --serial f1a524f0 \
  --host-lan-ip "<Mac LAN IPv4>" \
  --json-out "<local final gate report JSON>"
```

- 退出码：`0`（PASS）/ `2`（BLOCKED）/ `64`（用法/基线错误）
- 门禁总览：`overall=...`，`eligible_for_manual_signoff=...`，`t14_done_by_gate=false`

| 检查项 | 结果 | 证据/说明 |
| --- | --- | --- |
| processes（无测试/构建进程） |  | `ps`/`lsof` 前后对照，仅列 PID/名称，不列秘密 |
| listeners（测试端口/网关 lease/pf anchor） |  |  |
| profile_lease（flock 探测） |  |  |
| forwarding（IPv4=0, IPv6=0） |  |  |
| pf（root 可读、无 ProxyBot anchor/文件） |  |  |
| launchd（无 ProxyBot job/plist） |  |  |
| formal_profile（哈希/模式/无意外文件） |  |  |
| temp_sensitive（无 ca.key/raw DB/HAR/pcap/secret） |  |  |
| host_network（Mac 网关+example.com HTTP/HTTPS） |  |  |
| phone_state（代理/DHCP/VPN/Wi-Fi validated/下载物） |  |  |
| owner_attestation（机主标准 UI 证明+截图哈希） |  |  |
| dependencies（MIN-71 依赖账本） |  |  |

### 3.1 进程/监听/lease/pf 前后对照（脱敏）

- 测试结束前（只读快照，归属其他执行线的资源不得由 T14 误删/误停）：
- 所有执行线正常停止后：
- 监听端口：默认 8088/8089/8090/8899、测试端口段 18088–19899、任意 proxybot/sing-box/wireguard 监听：
- `/tmp/proxybot-gateway-backend.lease`（0 字节/无持有者）与 transition：
- `/etc/pf.anchors/com.proxybot`、`pfctl -s Anchors`、`pfctl -a ... -sr`、`pfctl -s info`：
- `net.inet.ip.forwarding` / `net.inet6.ip6.forwarding`：
- launchd job/plist：
- 门禁要求：全部 PASS；任何 UNVERIFIED（例如非 root 运行）都不得签收。

### 3.2 正式 profile 核对（不提交实际哈希/密钥）

- 基线来源（何时、由谁、是否测试前状态）：`<local baseline JSON>`
- 核对内容：ca.key / ca.pem / history.sqlite / rules/rules.yaml / rules/passthrough.txt 的字节数、SHA-256、模式；
  history.sqlite-wal=0、profile.lock=0；无 gateway-handoff.json / profile.json / quic-policy / captures。
- 已知注意：早先非隔离轮次曾触碰 `history.sqlite-shm` mtime（如实披露，不删除/重建用户 profile）。
- 本次发现/处置的意外文件（例如 root 所有的 `quic-policy`）：<由谁在何时以何种权限处置>
- 结论：PASS / FAIL（不得写 PASS 若基线是占位符或文件有变化）。

### 3.3 敏感临时数据清理（只删本次已知路径，保留其他执行线证据直至其结束）

| 路径（仅本地/脱敏） | 归属执行线 | 敏感类型 | 删除者/时间 | 验证 |
| --- | --- | --- | --- | --- |
|  |  | ca.key / history / peers / handoff / pcap / HAR / 其他 |  |  |

- [ ] 无临时 ca.key / peer 私钥 / handoff / 一次性配置。
- [ ] 无原始 history.sqlite / pcap / HAR / secret 文件（SQLite `-wal/-shm` 也视为原始 DB 片段）。
- [ ] 证据已脱敏并重算 MANIFEST（见第 6 节）。
- [ ] 未碰正式用户 profile / CA / 规则，未删无关个人文件。

## 4. 手机恢复（Xiaomi 9 `f1a524f0`，仅标准 UI / 正常系统操作）

### 4.1 当前现场与恢复结果

- 当前 Wi-Fi 已连接：是/否；系统验证（VALIDATED）：是/否。
- 代理：`settings get global http_proxy` = `null`；Wi-Fi 配置 `Proxy settings: NONE`；活动 LinkProperties 无 `HttpProxy`。
- 旧代理缓存（`HTTP proxy:` 字段）：无 / 有（若有，记录正常重启与重启后复核结果）。
- IP 设置：`IP assignment: DHCP`；活动默认路由/网关与 DHCP `ServerAddress` 一致（不是主机 LAN IP）；DNS 自动。
- 活动 Wi-Fi 能力：`VALIDATED`、`NOT_VPN`；无 VPN NetworkAgentInfo；`always_on_vpn_app=null`。
- 下载物：`/sdcard/Download` 中 proxybot 文件计数：0（删除前清单：`proxybot-ca.crt`、`proxybot-ca (1).crt`、`proxybot-phone-mi9-ca.crt` 等，以实际为准）。
- 用户 CA：清理前 ProxyBot Local CA 实际条目数：___；清理后：___（必须为 0）；
  无关用户 CA 总数清理前：___；清理后：___（必须不变）。**不得因旧记录假定仍为两条或已清空，必须重新清点。**
- 浏览器：Chrome 打开 `<URL>` 正常加载（HTTP/HTTPS），无需代理密码/证书警告。
- ProxyBot 记录：代理 Off 且 Gateway 停止后，不再出现新流量记录。
- 操作者说明（机主）：

### 4.2 机主亲自完成的步骤（自动化不得触碰 BiometricPrompt/PIN）

1. 机主解锁手机并亲自在 BiometricPrompt/PIN 界面完成确认；不记录、不转述 PIN/生物信息。
2. 设置 → WLAN → 当前网络详情 → 代理=无；IP 设置=DHCP/自动（若显示静态，改回 DHCP，使 IP/路由器网关/DNS 都自动），保存。
3. 若仍有旧代理缓存：正常重启一次，重启后重新确认代理=无、IP=DHCP。
4. 设置 → 更多连接/ VPN：确认无测试 VPN/WireGuard 开启。
5. 信任的凭据 → 用户：清点并**仅**移除名称为 `ProxyBot Local CA` 的测试条目；保留 ProxyPin CA、Charles Proxy CA 及其他用户证书；记录前后条目数并截图（只显示/计数 ProxyBot 条目与无关证书总数）。
6. 文件管理/浏览器下载：删除 `proxybot-ca.crt`、`proxybot-ca (1).crt`、`proxybot-phone-mi9-ca.crt` 及测试 HTML/配置/截图临时文件；保留个人文件。
7. 打开 Chrome 访问 `https://example.com/` 验证正常联网；确认无代理密码/证书警告。
8. 按模板填写机主证明 JSON，附脱敏截图路径与 SHA-256。

### 4.3 手机证据

- 机主证明：`<local attestation JSON>`；attested_by / attested_at：
- 截图文件与哈希（只列脱敏截图）：

## 5. 剩余阻塞 / 未满足项（若存在，T14 保持 Todo）

- [ ] 前置 issue 未 Done：
- [ ] 其他执行线仍在运行：
- [ ] 宿主残留/未验证（root 不可读、pf anchor、lease、进程）：
- [ ] 正式 profile 偏差：
- [ ] 敏感临时数据残留：
- [ ] 手机代理/DHCP/CA/下载物/联网未复核：
- [ ] 机主证明/截图缺失或哈希不匹配：
- [ ] 证据未脱敏或 MANIFEST 未重算：

只要有任何一项勾选，结论必须是 **BLOCKED，T14 不标 Done**。

## 6. 最终签收清单

- [ ] 最终门禁以 root 完整运行，整体 PASS（退出码 0），报告已保存本地并纳入脱敏证据。
- [ ] 所有前置 issue 状态 Done 且 MIN-71 账本 `all_required_done=true`。
- [ ] 机主标准 UI 步骤与前后截图/计数完成，attestation 通过校验。
- [ ] 宿主无敏感临时数据、无测试进程/监听/lease、pf/forwarding 恢复。
- [ ] 手机代理=无、IP=DHCP/自动、无 ProxyBot CA、无代理下载物、VPN off、Wi-Fi 连接且正常上网。
- [ ] 脱敏证据与 MANIFEST 已生成并验证（`shasum -a 256 -c MANIFEST.sha256`）。
- [ ] 最终报告已回写 MIN-85 与 MIN-71（Codex/主代理）。
- [ ] 没有任何“准备完成=清理完成=签收完成”的误写。

签收结论（仅全部满足时）：`ELIGIBLE_FOR_MANUAL_SIGNOFF → Codex/机主确认后 T14 Done`
签收人/时间：
