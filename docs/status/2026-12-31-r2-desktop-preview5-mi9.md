# R2 — Desktop Preview.5 普通用户显式代理真机验收（Xiaomi MI 9 补充矩阵，2026-12-31）

结论：**部分通过；R1 已确认的机主 PIN 门槛本轮未重试。** 证书安装、受信任 HTTPS、普通浏览器、WSS 记 BLOCKED/UNEXECUTED。
本轮只做一轮 Desktop Preview.5（MI 9 补充矩阵）；未做 Gateway/T06/T07、未重做 R1、未启动其他手机、未本地构建/打包/生成 App。
证据位于 `/private/tmp/proxybot-r2-2026-12-31/`（脱敏证据 `evidence/`，`MANIFEST.sha256` 覆盖 531 个文件并校验通过）。报告未提交，等待监督复核。

## 1. 输入工件与 commit 复核（只读）

- 输入 tar（监督者下载）：`proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`，SHA-256 `c2e35bcd0a5453257c7cdbadaba2b1d5a01c036d90342fe5e145be526b8ee5bf`，与随包 `.sha256` 及 GitHub Release asset digest `sha256:c2e35bcd…` 一致。已只读复制并解包到 `/private/tmp/proxybot-r2-2026-12-31/artifact/extracted`；输入目录未改。
- `release-manifest.json`：`release.tag/source.tag=desktop-v0.0.1-preview.5`，`release.commit/source.commit=acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`，`archive.sha256=c2e35bcd…`。
- 包内：`ProxyBot.app/Contents/MacOS/ProxyBot` GUI SHA-256 `2924872b431d5a78c4dabe86239bee82d60b92dd03d62db72ec8902b4a0bfae5`（Mach-O arm64，58,654,640 B）；`Contents/Resources/bin/proxybot` sidecar SHA-256 `0de9c3fa8c1cbda97eff374f840358ef33f4ada4773fcf98d4fd545cb358f2d3`（`proxybot 2.2.0`，与 R1 同一 CI 二进制）。adhoc 预览签名，未 Developer ID 签名/公证；`RELEASE-STATUS.txt` 明示 UNSIGNED PREVIEW。
- GitHub Release `desktop-v0.0.1-preview.5` 存在（prerelease）；CI run `52531408645` `conclusion=success`、`headSha=acb8f2b…`、workflow `Desktop Preview release (unsigned preview)`。
- 证据：`tar.sha256`、`tar-sha-check.txt`、`internal-hashes.txt`、`internal-file.txt`、`formal-app-baseline.txt`。

## 2. 隔离启动（直接启动解包二进制，非 `open`、非正式 app）

- 启动方式：直接执行 `/private/tmp/proxybot-r2-2026-12-31/artifact/extracted/ProxyBot.app/Contents/MacOS/ProxyBot`（不经过 LaunchServices），显式注入环境：
  - `PB2_DATA_DIR`=`PROXYBOT_DATA_DIR`=`/private/tmp/proxybot-r2-2026-12-31/run/profile`
  - `PB2_PROXY_PORT=18188`、`PB2_TRANSPARENT_PORT=18189`、`PB2_CA_PORT=18190`、`PB2_WEB_PORT=0`
  - `PB2_SPIKE_STATUS_FILE=/private/tmp/proxybot-r2-2026-12-31/run/gui-status.json`、`PB2_INITIAL_ROUTE=setup`、`PROXYBOT_LAN_IP=192.168.3.207`
  - 未设置 `PB2_BIND_LOOPBACK`（`bind_lan=true`，代理监听 LAN）。
- 实际监听（PID 15515）：`*:18188`（显式代理）、`127.0.0.1:18189`（明文适配）、`192.168.3.207:18190`（公开 CA 页）。**web 端口未监听**（Desktop 生产外壳不经 Lite Web UI/API，`setup` 显示 `web=未监听`；流量核对改用其真实 engine DB）。
- 状态文件：`backend=proxybot-engine`、`phase=running`、`route=setup`、`connection=已连接`、`bridge_running=true`、`backend_error_kind=null`。profile 内 `profile.lock` 为锁文件，无其他 bridge/state 路径；状态路径为上述 `gui-status.json`。
- 隔离证据：`lsof -p 15515` 显示仅打开 `/private/tmp/proxybot-r2-2026-12-31/run/profile` 下的 `profile.lock`、`history.sqlite*`，对 `~/Library/Application Support/ProxyBot` 与 `proxybot` 的引用数 = 0；未启动/未触碰 `/Applications/ProxyBot.app`。正式 profile 基线中 `ca.pem`/`ca.key`/`history.sqlite`/`profile.lock` 的 mtime 与哈希未变；仅 `history.sqlite-shm` 的 mtime 在 09:23:39 变化（该时刻并行的 T08 会话进程 PID 15354 正在运行，本进程无任何正式 profile 引用，故非本进程所为）。
- 真实 Desktop Rune UI/engine 证据：用同一解包二进制、同一隔离 profile/端口做 headless Setup 渲染（`--snap --tree --size 920x720 --scale 2 --theme light --at 1.5 --settle`），状态 `backend=proxybot-engine`、`phase=stopped`、`bridge_joined=true`、`tasks_stopped=true`、`bridge_closed=true`、`quit_cleanup_count=1`、`route=setup`；渲染图 `setup-headless.png` 真实显示 “ProxyBot 原生客户端 · Rune 生产外壳 / Setup · 设置与诊断”、`proxy=18188 · transparent=18189 · web=未监听 · ca=18190 · lan=192.168.3.207` 与公开 CA 二维码。常驻 GUI 另有 `gui-status-running.json`。
- 说明：本机 `screencapture` 无屏幕录制权限（`could not create image from display`），未取得常驻 GUI 窗口截图；真实 Rune UI 的视觉证据来自同一二进制的 headless 渲染（`setup-headless.png`）与其树/状态文件，未用旁路 CLI 替代。
- 证据：`isolation-lsof.txt`、`gui-status-running.json`、`setup-headless.png`、`setup-headless-tree.json`、`formal-profile-baseline.txt`、`formal-profile-after.txt`。

## 3. 公开 CA 页与二维码

- Desktop Setup（真实后端）报告 `CA：page=http://192.168.3.207:18190/`，公开 CA 二维码可用；`setup-headless.png` 中二维码经 cv2 解码为 `http://192.168.3.207:18190/`，与该后端 `ca_page_url` 一致（`qr-decoded.txt`）。
- 主机侧访问 `http://192.168.3.207:18190/` → HTTP 200，标题 “ProxyBot 公开 CA 证书”（Desktop 中文页，与 R1 Lite 英文页不同）；`/ca.crt` → 200，664 B，SHA-256 `b884d3c92277fed2e2448f3d9d4e41b0fc93722c8b0aeeb6fb0f726b46cffbbb`，与隔离 profile 公开 `ca.pem` `cmp` 一致；`1 CERTIFICATE`、`0 PRIVATE KEY`；subject/issuer `CN=ProxyBot Local CA`，SHA-256 指纹 `2F:AF:59:E9:F2:93:CD:39:0C:40:DF:8F:40:65:F9:A1:A8:39:D5:9F:81:16:91:E1:D8:C8:AF:8D:2F:BB:94:ED`。
- 物理系统相机实扫：**UNEXECUTED**（现有自动化无法物理对准摄像头；不以直接导航或主机解码冒充实扫）。
- 证据：`setup-headless.png`、`qr-decoded.txt`、`ca-page.html`、`ca-page-headers.txt`、`ca-crt-headers.txt`、`ca-downloaded.crt`、`ca-hashes.txt`、`ca-page-info.txt`、`ca-profile-info.txt`、`ca-profile.sha256`。

## 4. 手机侧执行（MI 9，serial f1a524f0，普通用户标准 UI；流程输入由 ADB 发送）

基线（本轮复核）：Wi-Fi 详情 代理=无、IP 设置=DHCP；`信任的凭据→用户` 空（0 条）；仅 MIUI 内置浏览器（`com.android.browser`，无 Chrome 等）。历史 `/sdcard/Download/proxybot-phone-mi9-ca.crt`（579 B，2026-12-26）保持不动。

| # | 条件 | 结论 | 实测 / 证据 |
| --- | --- | --- | --- |
| 1 | 公开 CA 二维码物理相机实扫 | **UNEXECUTED** | 见上；主机解码仅作补充；手机用 MIUI 浏览器以普通导航直接打开 `http://192.168.3.207:18190/`。 |
| 2 | MIUI 浏览器打开 Desktop 公开 CA 页并真实点击下载 `ca.crt`，核对手机落盘 bytes/SHA 与 Desktop 公开 `ca.pem`，记录 Desktop DB 的 `GET /ca.crt` 与手机 IP | **PASS** | 浏览器打开 CA 页（标题 “ProxyBot 公开 CA 证书”），点 “下载 CA 证书 / Download ca.crt” → 保存文件 → 立即下载，落盘 `/sdcard/Download/DLManager/proxybot-ca.crt` 664 B，SHA-256 `b884d3c9…` 与 Desktop 公开 `ca.pem` 相同（`cmp` 一致；1 CERT、0 KEY）。代理开启后再次经标准 UI 下载为 `proxybot-ca-1.crt`（同哈希），Desktop engine DB（`history.sqlite`）出现 id 9 `GET http 192.168.3.207 /` 200 2714 B、id 10 `GET http 192.168.3.207 /ca.crt` 200 664 B，`client_ip=192.168.3.235`、`source_type=local_proxy`、`resp_truncated=0`。（首次下载时代理尚未开启，CA 页监听器直连不入 engine DB；二次下载补齐 DB 记录；均未使用旧 579 B 文件或 adb push。）证据：`ca-phone-downloaded.crt`、`ca-phone-downloaded-proxied.crt`、`ca-phone-hash-compare.txt`、`db-ca-page-rows.txt`、`ui/02-desktop-ca-page.*`、`ui/03-*`、`ui/04-ca-downloaded.png`、`ui/23-*`、`ui/24-*`。 |
| 3 | 标准 Wi-Fi UI 设手动代理为 Desktop 隔离代理端口（IP/DNS 保持 DHCP/自动），手机加载 `http://example.com/`，核对 Desktop 真实 engine DB 有来自 192.168.3.235 的 `/` 与 `/s.js` 200、577/1963 B、完整 body/truncated=false | **PASS** | 标准 UI：代理=手动、主机 `192.168.3.207`、端口 `18188`，IP 设置=DHCP（详情复核与截图）。浏览器正常显示 Example Domain。Desktop engine DB：id 5 `GET http example.com /` 200 577 B；id 1、id 8 `GET http example.com /s.js` 200 1963 B；均 `client_ip=peer_ip=192.168.3.235`、`source_type=local_proxy`、`resp_truncated=0`、`error=null`；DB `resp_body` SHA-256 与实时公开内容一致（`/`=`25ddf2c8…62e484`，`/s.js`=`535ef2c3…925b0a`）；UA 为 `MI 9 … MiuiBrowser/20.34.1021215`。首次加载时 `/` 命中浏览器既有缓存（仅 `/s.js` 入 DB），刷新产生 304；按标准 UI 清理浏览器缓存并结束浏览器后重新访问，得到 `/` 200（577 B，id 5）与 `/s.js` 200（1963 B，id 8，另 id 1）。全程未改 IP/DNS/路由器。证据：`ui/05-*`、`ui/06-*`、`ui/07-*`、`ui/08-*`、`ui/09-*`、`ui/10-wifi-detail-verify-proxy.*`、`ui/11-browser-example-http.*`、`ui/18-browser-clear-data.*`、`ui/19-*`、`ui/20-browser-example-http-fresh2.*`、`db-requests-example-summary.txt`。 |
| 4 | 未信任 CA 访问 `https://example.com/`：只记录安全警告、leaf/issuer=本轮 Desktop ProxyBot Local CA、TLS attempt；绝不点继续 | **PASS（警告负例）** | MIUI 浏览器显示 “安全警告 / 该网站的安全证书有问题”；查看证书：颁发给 CN=`example.com`、颁发者 CN=`ProxyBot Local CA`、“该证书并非来自可信的授权中心”、序列号 `00:E3:1F:4D:CB:C7:B7:B7:3A`。**未点“继续”**、未绕过。Desktop DB `tls_attempts` 有 2 条 `example.com` 记录（id 17、68），`client_ip=192.168.3.235`、`passthrough=0`。证据：`ui/21-https-untrusted.*`、`ui/22-https-cert-detail.*`、`db-tls-example-summary.txt`。 |
| 5 | 证书安装 / 受信任 HTTPS / 普通浏览器 / WSS | **BLOCKED / UNEXECUTED** | 按 R2 指令未再次打开安装/PIN 提示。引用 R1 已确认门槛：同一系统安装用户 CA 会弹机主 PIN 确认；设备仍无第三方普通浏览器（仅拒绝用户 CA 的 MIUI 浏览器）。未用 `curl --cacert` / MIUI TLS attempt / mock 替代；未安装任何 CA（`信任的凭据→用户` 收尾仍为空）。 |
| 6 | 标准 UI 恢复 proxy=无，复验 DHCP、WIFI VALIDATED、直接浏览正常且 Desktop 不再新增手机请求 | **PASS** | 标准 UI 将 代理 改为 无 并保存；Wi-Fi 详情复核 代理=无、IP 设置=DHCP；Connectivity：WIFI `VALIDATED`；用绕缓存 URL `http://example.com/?r2restore=1` 直接浏览正常显示 Example Domain；Desktop DB `requests_total=10`、`tls_total=79` 在恢复后浏览前后不变、再观察 12 秒仍不变（`r2restore` 行数=0；最后一条 TLS ts=09:29:50 CST，早于恢复完成），旧代理缓存已清除，无需重启。证据：`ui/26-*`、`ui/27-*`、`ui/28-wifi-detail-restored.*`、`ui/29-after-restore-direct-browse.*`、`proxy-after-restore.txt`、`connectivity-after-restore.txt`、`db-counts-before-restore.txt`、`db-counts-before-direct-browse.txt`、`db-counts-after-direct-browse.txt`、`db-counts-monitor-12s.txt`、`final-state.txt`。 |
| 7 | 清理：删除本轮手机下载的 Desktop CA 临时文件；停止 Desktop/engine；确认 bridge/lock/隔离端口释放；删除含 key/原始 DB 的临时 profile；脱敏证据 | **PASS** | 删除 `/sdcard/Download/DLManager/proxybot-ca.crt` 与 `proxybot-ca-1.crt`（复核 ENOENT）；历史 579 B 文件保留；`信任的凭据→用户` 为空（0 条）。Desktop 进程 PID 15515 已退出，18188/18189/18190 空闲，`profile.lock` 未持有；含 `ca.key`、原始 `history.sqlite*` 的 `run/` 已删除；证据中无关后台请求（含参数）已剔除/脱敏，未保存 PIN、cookie、账号正文、私钥或原始敏感抓包；`MANIFEST.sha256` 531 项校验通过。 |

## 5. 说明与下一步

- 本轮 Desktop 无独立 Web/HTTP API 监听（`PB2_WEB_PORT=0`，Setup 显示 `web=未监听`）；因此用原生 engine DB（隔离 profile 内 `history.sqlite`，只读查询并仅保留 example.com 脱敏摘要）核对流量，不伪造 API 结果。
- 未做 Gateway/T06/T07；未移动 Linear 状态；MI 9 结果仅作 MIN-68/MIN-76 的补充矩阵，不关闭要求 Mi 10（Android 13）的原验收，也不把历史 pre-policy 本地构建证据算最终通过。
- 本机 `screencapture` 无权限；如需常驻 GUI 窗口截图，需在具备屏幕录制权限的会话另行取图（非功能阻塞）。
- 保留项/数量：MI 9 上 ProxyBot Local CA 用户证书数量=**0**；本轮未做最终 T14 清理；历史下载文件 `/sdcard/Download/proxybot-phone-mi9-ca.crt`（579 B，2026-12-26）未触碰。
- 下一步：需机主亲手完成一次 PIN/生物确认并准备支持用户 CA 的普通浏览器（如 Chrome）后再续跑 HTTPS 解密/WSS；Desktop Preview.5 的普通显式代理链路（CA 页/下载/二维码后端、明文 HTTP、未信任 HTTPS 警告、恢复清理）在 MI 9 补充矩阵上已完成并凭证据通过。
