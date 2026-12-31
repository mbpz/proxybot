# D1 — 最终 main `6b66f95` 同 shared profile 受信任 HTTPS/WSS 与 Lite→Desktop→Lite 切换收口报告（2026-12-31）

**执行会话：** DeepSeek Harness D1（唯一 Xiaomi 9 `f1a524f0` 真机线）。**监督者：** Codex。
**时间：** 2026-12-31，Asia/Shanghai；18:44–19:03（本轮）。
**证据根目录：** `/private/tmp/proxybot-dsh-d1-6b66f95-trusted/`（`evidence/` + 本报告 + `MANIFEST.sha256`）。最终 main 工件与旧轮报告保留在 `/private/tmp/proxybot-dsh-d1-850eba2-ca/`（只读，未删）。
**约束：** 未改代码、未提交/打 tag/发布、未在本地 release build/package；未删除 worktree/分支；未启动/重试 Gateway（sudo 仍需密码）；未输入/代录/索取 PIN 或生物识别；未绕过任何证书告警；未读取或索取 Wi-Fi 密码。

## 0. 结论摘要（全部 PASS）

| 验收项 | 结果 | 关键证据 |
|---|---|---|
| 机主安装 `pb-shared.crt` 后用户凭据实际为共享 CA | **PASS** | 用户页两条 `ProxyBot Local CA`：第一条旧 `6D69…7C38`，第二条 **`1A36A5A545E782B6D9CF4E0F92FD37CF2564BAEC`**（与 shared profile `ca.pem` 一致）。`ui/35-trusted-list.png`、`ui/36-ca-first.png`、`ui/37-ca-second.png` |
| 最终 main Minimal `6b66f95` 同 shared profile 受信任 HTTPS | **PASS** | Chrome 正常显示 example.com，无证书告警。`ui/74-chrome-https-trusted.png`；DB `https example.com /?trusted=6 200 577B client=192.168.3.235 local_proxy resp_truncated=0`（id 7） |
| `/s.js` 抓取 | **PASS** | DB id 9 `https example.com /s.js?trusted=7 200 1963B local_proxy resp_truncated=0`；`ui/75-chrome-sjs.png` |
| WSS MITM 帧 | **PASS** | `ws.postman-echo.com`、`wss://ws.postman-echo.com/raw`；DB ws_frames id 1/2：c2s+s2c、opcode 1、25B、utf8、payload `proxybot-mi9-wss-20261231`、truncated=0；`ui/76-chrome-wss-test.png`（OPEN/SENT/ECHO） |
| Lite 重启保留 | **PASS** | pid 44328→48523、instance 变化；`client=lite`、CA 指纹 `59c9fd53…` 不变；`ca.pem`/`ca.key`/`rules/apps.yaml` 哈希不变；历史 14 req/2 ws/12 tls 保留；重启后再验 HTTPS（id 15 `?trusted=8 200 577B`）与 WSS（frames 3/4）。`lite-restart-verify.txt`、`ui/77`、`ui/78`、`ui/79` |
| 切最终 main Desktop `6b66f95` 同 profile 无需重装 | **PASS** | Desktop trial run `52941921018` / artifact `18320221661`（24,732,892 B，digest `0a31dbb1…`）/ 二进制 SHA-256 `203f210e…`（59,022,656 B，manifest commit `6b66f95`）；pid 48686、`client=desktop`、CA 指纹 `59c9fd53…` 不变、ca/rules 哈希不变、历史保留；Chrome 经同一手机手动代理：id 36 `https example.com /?trusted=9 200 577B`、ws_frames 7/8 c2s+s2c 25B；`ui/80`、`ui/81` |
| 切回最终 main Lite | **PASS** | pid 48872、`client=lite`、CA 指纹/密钥/规则不变；历史 41 req/8 ws/21 tls 保留；id 42 `https example.com /?trusted=10 200 577B`、ws_frames 9/10 c2s+s2c 25B；`ui/82`、`ui/83` |
| 手机恢复 | **PASS** | 代理=**无**，`settings get global http_proxy/global_http_proxy_host/global_http_proxy_port` 均 `null`；`Proxy settings: NONE`、`IP assignment: DHCP`、Wi‑Fi `VALIDATED`；Chrome 直连 `https://example.com/?direct=1` 正常；Lite 请求数保持 44 不再增长（仅一条此前 WSS 关闭帧 id 15 opcode 8 收尾到达）。`phone-restore-state.txt`、`ui/89-chrome-direct.png` |
| 清理与脱敏 | **PASS** | 所有测试进程停止、端口 18788/18789/18790/19899/18888 空闲；临时 shared profile（含 ca.key、原始 DB/WAL）删除；证据仅留公开 CA 证书、脱敏摘录与截图；无 PIN/cookie/私钥/原始 DB。`final-cleanup-predelete.txt` |

**最终共享数据库快照（停止 Lite 后）：** 44 requests（其中 https 9/更多；含全部测试行）、15 ws_frames、25 tls_attempts；全部 `client_ip=192.168.3.235`、`source_type=local_proxy`。详见 `evidence/final-shared-profile-db.txt`（查询摘录已把 Chrome 后台 URL 中的 `key=`/`cup2key=`/`cup2hreq=` 与 `AIza…` 脱敏为 `[REDACTED]`）。

## 1. 关键标识与哈希

- **最终 main commit：** `6b66f9530d65b913596dcf7375a9976b8bb53564`（PR #84，`Merge pull request #84 from mbpz/fix/min86-desktop-lock-pcap`）。
- **Desktop trial 工件：** run `52941921018` success；artifact `desktop-trial-macos-arm64` id `18320221661`，24,732,892 B，digest `sha256:0a31dbb1b222b803b401c64c67b4494b6a0d5b1e49273f7642907c48b035cd14`；二进制 `proxybot-desktop-trial-macos-arm64` 59,022,656 B，SHA-256 **`203f210e8ed239dfbbc1331fe7d96a7432be48283be11de9c7abb231892f7fa9`**；`trial-manifest.json` commit `6b66f95`、`run_id=52941921018`、desktop_version `0.0.2`、kind `desktop-trial-ci-only`（CI-only trial，非 Preview/stable）。
- **Minimal trial 工件：** run `52941920392` success；arm64 artifact `trial-minimal-arm64` id `18320403570`，5,233,886 B，digest `sha256:9bc4ba62e465a2a708774acb4ff17a00466ce4ac0e1560a4aefd3c267417c16d`；tar SHA-256 `0aeb429c…b096`；二进制 `proxybot 2.2.0` SHA-256 **`ef35cb5463439f313e48b31ece55c3ef5b90169f802503eb0f99663966bc679c`**（与 `850eba2` Minimal 字节一致）。
- **Shared profile CA（已由机主装入用户信任库，本轮核对）：** serial **`1A36A5A545E782B6D9CF4E0F92FD37CF2564BAEC`**，SHA-256 指纹 `59:C9:FD:53:4D:0F:53:FE:45:37:C8:97:94:D9:85:80:25:F1:A4:66:7B:65:23:A8:56:A5:65:8C:AC:8B:96:35`（`ca_fingerprint_sha256=59c9fd534d0f53fe4537c89794d9858025f1a4667b6523a856a5658cac8b9635`）；公开证书 `evidence/shared-profile-ca.pem` SHA-256 `5742dd97be46d71593e62de7be993fe0a9dbf37a77f004d314919932511db73a`（无私有密钥）。
- **Shared profile 保留不变量（三轮切换前后一致）：** `ca.pem` SHA `5742dd97…b73a`；`ca.key` SHA `de6787a120fb76dcda40182849850e2e8e380a009229ce9aecf6dbd3d5e807e2`（仅哈希留证，文件已删）；`rules/apps.yaml` SHA `c05a5cab5aefc9ae86245fdd8b16657902408997d254b63f7d43df4c0d79c283`；`profile_hash` 三轮均为 `e73ff4caec0ccc69a458b060973aac9733b2e7b8cba3636b9798414a33f06dcf`。
- 当前轮开始时本地仓库 HEAD 为 `6b66f95`（其他会话推进）；D1 未改任何仓库文件。

## 2. 设备与网络

- 设备：Xiaomi MI 9 `f1a524f0`，Android 11 / MIUI 12.5.6，解锁 `isKeyguardShowing=false`，主机 LAN `192.168.3.207`，手机 Wi‑Fi IP `192.168.3.235`，SSID HUWEI-G10Q0L。
- 手机标准 Wi‑Fi 手动代理：`192.168.3.207:18788`，IP 设置 DHCP，不使用网址留空。保存后系统确认 `Proxy settings: STATIC`、`HTTP proxy: [192.168.3.207] 18788 xl=`。
- **排障备注（已解决）：** 首次保存后 `Proxy settings: NONE` 且 Chrome 直连；原因是讯飞中文输入法把 `adb shell input text` 的 `.` 转成全角 `。`，导致主机校验失败、✓ 按钮禁用。切到输入法英文模式后分段输入 `192.168.3.207`，`Proxy settings` 变为 `STATIC`，Chrome 流量开始经代理并入库。测试结束后已把输入法切回中文模式（`ui/91/92`）。
- **恢复备注：** 恢复“无”后标准 UI 再次打开网络详情显示**代理=无、IP 设置=DHCP**（`ui/93-wifi-proxy-none-restored.png`）；`dumpsys wifi` 的 Wi‑Fi 配置对象仍打印旧 `HTTP proxy: [192.168.3.207] 18788 xl=` 字段，但同一 dump 中 `Proxy settings: NONE`、`settings get global http_proxy/global_http_proxy_host/global_http_proxy_port` 均为 `null`、Chrome 直连 `?direct=1` 正常且 Lite 请求数保持 44 不增长（仅一条 in-flight WSS 关闭帧到达），证明代理实际已停用；该行属 MIUI 配置字段残留，不影响行为。
- `uiautomator dump` 全程仍被系统 `Killed`，故 UI 证据使用只读 `screencap` PNG 与 `dumpsys`/`dumpsys activity top`；未修改安全设置。`dumpsys activity top` 调试 dump 已删除（仅留必要截图与文本证据）。

## 3. 时间线（2026-12-31 CST）

1. **18:44–18:47 只读核对用户 CA：** 用户页仅见两条同名 `ProxyBot Local CA`（新 CA 安装后出现）；分别点开：第一条 serial `6D69:21:D4:36:E1:2C:32:09:16:E9:8D:6B:07:C1:C2:74:6E:7C:38`（旧）；第二条 serial `1A:36:A5:A5:45:E7:82:B6:D9:CF:4E:0F:92:FD:37:CF:25:64:BA:EC`（新 shared CA）。**未删除旧 CA，未改信任库。**
2. **18:47 启动最终 main Minimal：** `/private/.../artifact/lite-6b66f95/extracted/proxybot` 以 `PROXYBOT_DATA_DIR=PATH --data-dir PATH` 使用保留的 shared profile（nohost进程默认端口同前），pid 44328，日志 CA SHA `59c9fd53…`。
3. **18:47–18:54 代理设置排障/生效：** 见 §2；标准 Wi‑Fi UI 保存为手动 192.168.3.207:18788。
4. **18:54–18:55 Lite 首轮验证：** Chrome `https://example.com/?trusted=6` 正常页面无告警（id 7，200，577B）；`/s.js?trusted=7`（id 9，200，1963B）；本地测试页 `http://192.168.3.207:18888/?wss=1` 显示 OPEN/SENT/ECHO，WSS 帧 1/2（c2s/s2c，25B，payload 一致）。
5. **18:55 Lite 停止→重启：** 端口 18788/18789/18790/19899 释放；再次启动同 shared profile，pid 48523 / instance `419ac08f…`，CA 指纹/密钥/规则/历史全部保留；Chrome `?trusted=8`（id 15）与 `?wss=2`（frames 3/4）复验 PASS。
6. **18:56 切最终 main Desktop：** 停止 Lite；以 `PB2_*`/`PROXYBOT_DATA_DIR` 同 shared profile 启动 `proxybot-desktop-trial-macos-arm64`（SHA `203f210e…`），pid 48686，`client=desktop`、`app_version=0.0.2`、CA 指纹不变、`?trusted=9`（id 36，200，577B）与 `?wss=3`（frames 7/8）PASS；`PB2_WEB_PORT=0`、Web UI 不监听（Desktop 设计）。GUI 运行状态留存 `evidence/gui-status-final.json`（phase=running、route=setup）。
7. **18:57 切回最终 main Lite：** 停止 Desktop；启动 Lite，pid 48872 / instance `231daa3d…`，`client=lite`，历史/规则/CA 不变；Chrome `?trusted=10`（id 42，200，577B）与 `?wss=4`（frames 9/10）PASS。
8. **18:57–18:58 手机恢复：** 标准 Wi‑Fi UI 选代理“无”→ 保存，返回 WLAN 列表；全局代理 null，`Proxy settings: NONE`、`DHCP`、Wi‑Fi `VALIDATED`；Chrome 直连 `?direct=1` 正常，Lite 请求数保持 44 不增长（仅 in-flight WSS close frame 到达）。手机回主屏；讯飞输入法由英文切回中文，手机留在主屏（不再运行 proxybot 进程）。
9. **18:58–19:03 清理/报告：** 停止 Lite 与本地测试 HTTP 服务器；确认 5 个端口空闲；删除 shared profile 与测试页目录；公开 CA/状态/脱敏摘录入证据；生成并校验 MANIFEST。**未启动 Gateway。**

## 4. 清理与保留

**已删除：** `/private/tmp/proxybot-dsh-d1-850eba2-ca/run/shared-profile/`（含 ca.key、history.sqlite、WAL/SHM、profile.json、rules）——按收口计划在所有证据保存后删除；`run/wss-test/`、`run/gui-status-final.json`（已复制入证据）；`evidence/ui/activity-top*.txt`、`dump-wifi.xml`。手机 `/sdcard/d1_trust_dump.xml` 与 `/sdcard/test_dump.xml` 本就不存在，无残留。

**保留：**
- 本目录 `REPORT.md`、`MANIFEST.sha256`、`evidence/`（截图 80+ 张、哈希/数据库脱敏摘录、启动/恢复/清理记录、公开 CA 证书、WSS 测试页副本、GUI 状态）。
- 最终 main 工件（只读）：`/private/tmp/proxybot-dsh-d1-850eba2-ca/artifact/lite-6b66f95/`、`artifact/desktop-6b66f95/`；旧轮报告 `...-ca/REPORT.md` 与 `...-ca/MANIFEST.sha256`。
- 手机侧：机主安装的新 CA 保留在用户信任库（旧 `ProxyBot Local CA` `6D69…` 也仍在；**未替机主删除**）；`/sdcard/Download/` 既有 `proxybot-ca.crt`(14:51)、`proxybot-ca (1).crt`(15:01)、`proxybot-ca (2).crt`(17:36)、`proxybot-phone-mi9-ca.crt`(579B)、`pb-shared.crt`(660B) 均原样保留，未改文件名/内容。Wi‑Fi 代理已恢复无。

**敏感检查：** `evidence/` 中无 `ca.key`、无 `*.sqlite*`、无 `PRIVATE KEY`；仅保留公开 X.509 证书 `shared-profile-ca.pem`（PLAINTEXT CERTIFICATE，1 个，660 B）。数据库摘录中的 `key=`/`cup2key=`/`cup2hreq=`/`AIza…` 已脱敏为 `[REDACTED]`。无 PIN、无 cookie、无原始请求/响应正文。

## 5. 备注/限制

- 本轮 `uiautomator dump` 不可用，以截图 + `dumpsys` 验证；Minor UI 状态以截图为证。
- Desktop 为 CI-only trial 二进制（`desktop-trial-ci-only`，非正式发布），仅本机真机验证使用。
- Gateway Beta 未执行（sudo 仍需密码，按约束不重试、不索取密码）；MIN-82 soak 已结束，`/tmp/proxybot-gateway-backend.lease` 现为 0 字节，无冲突。
- 独立 clean profile/正式 profile 未使用；本轮全部共享状态验证基于同一个 shared profile，三端切换未重装 CA。

## 6. 证据索引（`evidence/`）

- CA/信任：`ui/35-trusted-list.png`（用户页两条 `ProxyBot Local CA`）、`ui/36-ca-first.png`（旧 serial `6D69…7C38`）、`ui/37-ca-second.png`（新 serial `1A36…4BAEC`）、`shared-profile-ca.pem`（公开 CA，660B）。
- 代理设置与排障：`ui/40..66`、`ui/68..73`（Wi‑Fi 详情、手动/无代理、输入法英文/ASCII 主机、保存返回 WLAN 列表）、`ui/84..88`（恢复代理=无）、`ui/90..92`（设置/键盘中文恢复）。
- 最终 main Lite 首轮：`ui/74`（HTTPS 页面）、`ui/75`（/s.js）、`ui/76`（WSS OPEN/SENT/ECHO）、`lite1-phase-db-final.txt`、`final-lite1-start-and-db.txt`、`final-lite1.log`、`lite-trusted*.txt`。
- Lite 重启：`lite-restart-verify.txt`、`ui/77`、`ui/78`、`ui/79`、`final-lite-restart.log`。
- Desktop 切换：`pre-desktop-switch.txt`、`desktop-start-verify.txt`、`desktop-phase-db.txt`、`ui/80`、`ui/81`、`gui-status-final.json`、`final-desktop.log`（为空，GUI 状态在 status 文件）。
- 切回 Lite：`lite-back-verify.txt`、`lite-back-phase-db.txt`、`ui/82`、`ui/83`、`final-lite-back.log`、`final-shared-profile-db.txt`。
- 手机恢复/清理：`phone-restore-state.txt`、`final-cleanup-predelete.txt`、`ui/89-chrome-direct.png`。
- 测试页副本：`wss-test-page.html`（SHA-256 `a9eb4cf5…5110`）；`wss-http-server.log`。
- 早期核验：`initial-status.txt`、`db-and-ca-identity.txt`、`host-final-cleanup.txt`、`supervisor-unique-ca-note.txt`、`final-uiauto-dump-check.txt`、`final-start-precheck.txt`、`lite1-https-db.txt`、`lite-trusted-start.txt`、`final-main-*`（位于 `850eba2-ca/evidence`）。
- 清单：`/private/tmp/proxybot-dsh-d1-6b66f95-trusted/MANIFEST.sha256`（在本目录运行 `shasum -a 256 -c MANIFEST.sha256` 校验）。

## 7. Linear 更新

本轮用户授权“完成后更新脱敏报告并关闭 MIN-92 可行验收项”。已完成：给 **MIN-92** 追加本轮真机证据评论，并将该 issue 状态置为 **Done**（详见 Linear / 本会话最后一次工具调用结果）。未修改其他 issue（MIN-68/76 等保持原状）。
