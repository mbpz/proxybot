# MIN-68 onboarding closeout：报告与 MANIFEST 复核（2026-12-31）

- **监督指令：** supervisor 2026-12-31 20:12（MIN-68 onboarding closeout；长期报告与
  MANIFEST 复核；只列 onboarding 自身剩余必要项；Gateway/透明数据面移交
  MIN-77/MIN-86；普通用户核心路径与 QR/CA 公开信息完整性有证据即建议 Done）。
- **执行：** DeepSeek Harness；只读检查本工作树 tracked 文件。
- **工作树/分支：** `.agents/worktrees/dsh-min68-onboarding-closeout` ->
  `docs/min68-onboarding-closeout`。
- **基线：** `origin/main` `236fb43`（`Merge pull request #87 from
  mbpz/feat/min86-ipv6-gateway`）。
- **约束执行：** 未运行 release build 或本地打包；未操作手机/root/ADB；未修改
  Linear；未 push、未 merge。本次只新增本状态文档并本地提交。

## 结论

**建议 MIN-68 标 Done（在更新后的 gate 下）。** 普通用户的显式代理核心路径与
QR/CA 公开信息完整性均有证据：Xiaomi 9 上 Lite 与 Desktop 的 CA 下载、用户 CA
安装、受信任 HTTPS、WSS 与代理恢复已由 MIN-68 Lite 报告、MIN-76 Desktop 报告和
MIN-92 共享 CA 三端切换报告覆盖；Desktop/Lite 的公开 CA 页、QR payload 与
后端 URL 绑定性由 MIN-65/min66/min67 的已跟踪证据支撑；无 `ca.key`、私有密钥、
原始 SQLite、PIN、cookie 或真实请求正文进入被审阅证据。**未发现真实 onboarding
缺陷。**

唯一未执行的 onboarding 便利路径是 **Desktop 二维码在 Xiaomi 9 上的物理相机
实扫**（MIN-66/min65 只做主机侧 payload/URL/截图解码与真实 CA 页下载验证；
Xiaomi 9 的物理实扫证据在 Lite 侧）。它不阻塞 Done：Desktop 公开 CA 页面与下载
已在 Xiaomi 9 Chrome 直接访问验证（MIN-76），QR payload 本身已验证为后端真实
绑定的公开 CA 页面 URL，且同一 Xiaomi 9 已对 Lite 二维码完成物理实扫。详见 §3、
§6。

## 1. 证据总表（精确仓库路径 / 提交 / run）

| 项目 | 工件、提交与 run | 仓库证据路径 | 结论 |
| --- | --- | --- | --- |
| Xiaomi 9 + Lite `minimal-v2.2.0` 显式代理、受信任 HTTPS、WSS、恢复、物理 QR 实扫 | 已发布 `minimal-v2.2.0` aarch64 tar SHA-256 `7629fd2b6411d079cacb9c38063e276f1e4054920e2bcdf4d4b11963db1d86da`；`proxybot --version` `2.2.0`；报告提交 `d42ddb5` | `docs/status/2026-12-31-min68-mi9-lite-trusted-https-wss.md` | PASS（报告记录；报告引用的 `/private/tmp/proxybot-mi9-lite-20261231/evidence/` 未入库且当前不存在，无 MANIFEST） |
| Xiaomi 9 + Desktop Preview 5 显式代理、CA 下载、HTTPS `/s.js`、WSS、恢复 | 已发布 `desktop-v0.0.1-preview.5` 解包二进制，GUI SHA-256 `2924872b431d5a78c4dabe86239bee82d60b92dd03d62db72ec8902b4a0bfae5`；报告提交 `e5d00a3` | `docs/status/2026-12-31-min76-mi9-trusted-https-wss.md` | PASS（报告记录；报告引用的 `/private/tmp/proxybot-mi9-full-20261231/evidence/` 未入库且当前不存在，无 MANIFEST） |
| 同一共享 profile 的 Lite -> Desktop -> Lite、共享 CA、受信任 HTTPS/WSS、历史保留、无需重装 CA | 最终代码等价 main `6b66f95`；Minimal CI run `52941920392` / artifact `18320403570`；Desktop trial run `52941921018` / artifact `18320221661`；Minimal 二进制 SHA-256 `ef35cb5463439f313e48b31ece55c3ef5b90169f802503eb0f99663966bc679c`；Desktop 二进制 SHA-256 `203f210e8ed239dfbbc1331fe7d96a7432be48283be11de9c7abb231892f7fa9`；证据提交 `99ee27f` | `docs/status/2026-12-31-min92-shared-ca-trusted-mi9.md`；`docs/status/evidence/min92/2026-12-31-shared-trusted/REPORT.md`；`docs/status/evidence/min92/2026-12-31-shared-trusted/evidence/`（DB 摘录 `lite1-phase-db-final.txt`、`desktop-phase-db.txt`、`lite-back-phase-db.txt`；恢复/清理 `phone-restore-state.txt`、`final-cleanup-predelete.txt`、`host-final-cleanup.txt`；公开 CA `shared-profile-ca.pem`） | PASS（仓库内 MANIFEST 106/112 OK，6 个被 `.gitignore` 的日志缺失；原始临时目录 112/112 OK，见 §2） |
| Desktop 公开 CA 页只提供公开证书；`/ca.crt` 等于引擎 CA pem；secret 路径 404 | Desktop Preview 6 候选（`desktop-v0.0.1-preview.6` 仅为 tag 字符串，未创建/发布），base `7dbb6f6`；证据提交 `0a2ab75` | `docs/status/2026-12-27-min65-desktop-ca-http.md`；`docs/status/evidence/min65/real-ca-page-evidence.json`、`summary.txt`、`default-8090/`、`override-port/`、`conflict-8090/` | PASS（主机侧、真实打包候选 App；Xiaomi 9 Chrome 访问同类页面见 MIN-76） |
| Desktop QR payload = 后端 `SetupInfo.ca_page_url`（不是 `/ca.crt`），无秘密材料 | MIN-66 arm64 gate；证据提交 `6f3ba6f` | `docs/status/2026-12-27-min66-public-ca-qr.md`；`docs/status/evidence/min66/qr-decode.txt`、`observed-ui-values.txt`、`setup-ca-qr.png`、`guide-public-ca-qr.png`、`scope-and-limits.txt` | PASS（payload/URL/主机解码；**Desktop 物理相机实扫未执行**） |
| Lite 公开 CA 页、`/ca.crt`、`/api/qr.svg?data=<ca_page_url>`、无 WireGuard/私钥内容 | MIN-67；证据提交 `9acea43` | `docs/status/2026-12-27-min67-lite-wifi-ca.md`；`docs/status/evidence/min67/smoke.txt`、`minimal-test.txt`、`ui-regression-test.txt`、`MANIFEST.sha256` | PASS（debug 构建+测试/冒烟；无 release 打包） |
| Lite 2.2.0 发布准备证据（CI 语义）与 RC smoke | 证据提交 `d262fa8`；包产物 SHA-256 记录于 `rc-smoke.txt` 为 checksum 侧车 `03979e71...`；`SMOKE RESULT: PASS (PASS=25 FAIL=0)` | `docs/status/evidence/minimal-2.2.0-release/package.txt`、`rc-smoke.txt`、`scope.txt`、`MANIFEST.sha256` | PASS（历史记录；本次未构建/打包） |
| Android 用户 CA 指南与边界（MIUI/OEM/pinning、不 root、不关闭警告、清理） | MIN-57 Android CA 指南；证据提交 `f288cc4` | `docs/status/evidence/min57-android-ca/observed-ui-values.txt`、`scope-and-limits.txt`、`MANIFEST.sha256` | PASS（UI/指南证据，无新的物理验收声明） |
| 引导与清理/版本文档一致性修复 | MIN-70 文档修复提交 `90ed168`（是 HEAD 祖先）；当前 HEAD 中仍存在修复文本 | `docs/status/2026-12-31-min70-doc-consistency.md`；`desktop/src/guide.rs`、`minimal/web/ca.html`、`crates/proxybot-engine/src/runtime/ca_page.rs`、`docs/getting-started.md` 等 | PASS（文档项；MIN-84/T13 的人工键盘/焦点/中文 IME/读屏等另行保持 In Progress） |

说明：MIN-92 的最终 main 为 `6b66f95`；本 closeout 基线 `236fb43` 在其后有 27 个
提交。`git log --oneline 6b66f95..HEAD --` 对 onboarding 相关路径
（`crates/proxybot-engine/src/runtime/ca_page.rs`、`desktop/src/ca_qr.rs`、
`desktop/src/guide.rs`、`minimal/src/web.rs`、`minimal/web/ca.html`、
`minimal/web/index.html`、README/用户文档）只显示 `3229b65
feat(min86): project aggregate flow evidence into gateway UI state`；未改 QA/QR/CA
页实现或用户引导。因此 MIN-92 证据对当前 HEAD 的 onboarding 路径仍有代表性，但
它证明的是 `6b66f95` 的 CI-only trial 工件，不是 `236fb43` 的新发布工件。

## 2. MANIFEST 校验结果与命令

所有校验均为只读；在对应目录执行：

```bash
(cd docs/status/evidence/min92 && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/min92/2026-12-31-shared-trusted && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/min66 && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/min65 && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/min67 && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/min57-android-ca && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/min57 && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/min54 && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/min69 && shasum -a 256 -c MANIFEST.sha256)
(cd docs/status/evidence/minimal-2.2.0-release && shasum -a 256 -c MANIFEST.sha256)
```

| 目录 | 结果 |
| --- | --- |
| `docs/status/evidence/min92` | exit 0，**14/14 OK** |
| `docs/status/evidence/min92/2026-12-31-shared-trusted` | exit 1，**106/112 OK，6 缺失**（仓库内） |
| `docs/status/evidence/min66` | exit 0，**19/19 OK** |
| `docs/status/evidence/min65` | exit 1，**35/41 OK，6 缺失**（仓库内） |
| `docs/status/evidence/min67` | exit 0，**8/8 OK** |
| `docs/status/evidence/min57-android-ca` | exit 0，**19/19 OK** |
| `docs/status/evidence/min57` | exit 0，**16/16 OK** |
| `docs/status/evidence/min54` | exit 0，**19/19 OK** |
| `docs/status/evidence/min69` | exit 0，**14/14 OK** |
| `docs/status/evidence/minimal-2.2.0-release` | exit 0，**10/10 OK** |

### 2.1 缺失项的根因与原始证据复核

MIN-92 shared-trusted 缺失的 6 项均为运行日志：

- `evidence/final-desktop.log`（原文件 0 B）
- `evidence/final-lite-back.log`
- `evidence/final-lite-restart.log`
- `evidence/final-lite1.log`
- `evidence/lite-trusted.log`
- `evidence/wss-http-server.log`

```bash
git check-ignore -v docs/status/evidence/min92/2026-12-31-shared-trusted/evidence/final-lite1.log
# -> .gitignore:17:*.log
git ls-files docs/status/evidence/min92 | grep '\.log$'
# -> 无输出
while read -r h f; do git ls-files --error-unmatch \
  "docs/status/evidence/min92/2026-12-31-shared-trusted/$f" >/dev/null 2>&1 || echo "$f"; done \
  < docs/status/evidence/min92/2026-12-31-shared-trusted/MANIFEST.sha256
# -> 上述 6 个 log
```

原始临时证据根目录仍在，MANIFEST 字节一致，且全部 112 项通过：

```bash
shasum -a 256 docs/status/evidence/min92/2026-12-31-shared-trusted/MANIFEST.sha256 \
          /private/tmp/proxybot-dsh-d1-6b66f95-trusted/MANIFEST.sha256
# 两者均为 2cf66c5c724f0663bfb1b276f902d19e39cbebea81a7bc961074672f4628c3a7
(cd /private/tmp/proxybot-dsh-d1-6b66f95-trusted && shasum -a 256 -c MANIFEST.sha256)
# exit 0；112/112 OK
```

MIN-65 缺失的 6 项为 `conflict-8090/`、`default-8090/`、`override-port/` 三个场景
各有的 `open-stderr.log`/`open-stdout.log`，同样属于 `*.log` 忽略范围；当前没有
对应临时目录可复核（`ls -d /private/tmp/*min65*` 无结果）。就仓库内 tracked
文件而言，35/41 通过，缺失项均为运行日志，不影响已跟踪的 CA 页/证书/秘密路径
证据。

### 2.2 私钥、秘密与公开 CA 完整性检查

```bash
git grep -nE 'BEGIN [A-Z ]*PRIVATE KEY' -- \
  docs/status/evidence/min92 docs/status/evidence/min66 docs/status/evidence/min65 \
  docs/status/evidence/min67 docs/status/evidence/min57-android-ca \
  docs/status/evidence/min57 docs/status/evidence/min54 docs/status/evidence/min69
# -> 无输出
git ls-files docs/status/evidence/min92 docs/status/evidence/min66 \
  docs/status/evidence/min65 docs/status/evidence/min67 \
  docs/status/evidence/min57-android-ca docs/status/evidence/min57 | \
  grep -iE '\.key$|\.sqlite|\.db$|\.p12|\.pfx|\.har$|\.pcap|id_rsa|private'
# -> 无输出
grep -c 'BEGIN CERTIFICATE' docs/status/evidence/min92/2026-12-31-shared-trusted/evidence/shared-profile-ca.pem
# -> 1
grep -c 'PRIVATE KEY' docs/status/evidence/min92/2026-12-31-shared-trusted/evidence/shared-profile-ca.pem
# -> 0
shasum -a 256 docs/status/evidence/min92/2026-12-31-shared-trusted/evidence/shared-profile-ca.pem
# -> 5742dd97be46d71593e62de7be993fe0a9dbf37a77f004d314919932511db73a
```

`shared-profile-ca.pem` 为 660 B 公开 X.509 证书，SHA-256 与
`2026-12-31-min92-shared-ca-trusted-mi9.md` 和 `REPORT.md` 一致。MIN-92
`REPORT.md` 中的 `PRIVATE KEY` 字样出现在“证据中无 PRIVATE KEY”的否定声明里，
不是密钥材料。MIN-65 的 `real-ca-page-evidence.json` 记录 `/ca.key`、
`/gateway-handoff.json`、`/wireguard/peers.json`、`/../ca.pem` 均 404，且
`profileCaKeyCopiedToEvidence=false`。Lite 侧 MIN-67 测试
`web::core_parity_tests::ca_page_is_public_wifi_only_onboarding_without_wireguard`
通过，公开页只含公开 CA/引导，不含 WireGuard/私钥内容。

### 2.3 R1/R2 报告核实

```bash
git ls-files | grep -iE '(^|/)(r1|r2)'
# -> 无匹配（仅存在不相关的 r10b 文件）
git grep -nE '\bR1\b|\bR2\b' -- docs/status HANDOFF.md
# -> 无匹配
```

结论：**R1/R2 报告不在本工作树/origin/main 的 tracked 文件中，无法复核，也不
作为本 closeout 的证据。** 如它们在某个 `/private/tmp` 目录中，需要所有者另行
归档并生成 MANIFEST；本次不读取主 checkout 的 untracked 文件，也未把缺失当作
onboarding 产品缺陷。

## 3. 唯一剩余 onboarding 必要项与状态

| ID | onboarding 项目 | 状态 | 依据/说明 |
| --- | --- | --- | --- |
| O1 | Desktop 公开 CA 页面可达、下载 `/ca.crt` 与引擎 CA 一致、仅公开信息、秘密路径 404 | **PASS** | MIN-65 真实打包候选 App 证据（host 侧）；Xiaomi 9 上 Chrome 直接打开公开 CA 页并下载 660 B 证书见 MIN-76 |
| O2 | Desktop QR payload 为后端绑定的公开 CA 页面 URL、不是 `/ca.crt`、无秘密材料 | **PASS** | MIN-66 `qr-decode.txt`：两项真实 arm64 截图均解码为 `http://192.168.3.207:56745/`；`payload_is_page_url_not_direct_ca_crt=true`；`no_secret_material_in_qr_payload=true` |
| O3 | Lite 公开 CA 页、`/ca.crt`、QR `/api/qr.svg` 以 CA 页面 URL 为数据、无 WireGuard/私钥 | **PASS** | MIN-67 smoke + Rust/UI 测试；`MANIFEST` 8/8 |
| O4 | Xiaomi 9 上 Lite 二维码物理相机实扫打开 setup 页 | **PASS**（报告记录） | MIN-68 报告：用户用 Xiaomi 9 系统相机物理扫描主机屏幕，MIUI 浏览器打开 `192.168.3.207:18390/`，标题 `ProxyBot device setup`；不是主机自解码，也不是手输 URL。原始证据目录当前缺失，见 §6 |
| O5 | Xiaomi 9 + Lite 显式代理普通用户路径（HTTP/HTTPS/WSS、CA 下载/用户安装、恢复） | **PASS** | MIN-68 报告覆盖已发布 Lite 2.2.0；MIN-92 tracked 证据覆盖 `6b66f95` CI-only Minimal trial 的 Lite 阶段（DB id 7 `https example.com /?trusted=6 200 577B`；id 9 `/s.js 1963B`；ws_frames 1/2 c2s+s2c 25 B） |
| O6 | Xiaomi 9 + Desktop 显式代理普通用户路径（HTTP/HTTPS/WSS、CA 下载/用户安装、恢复） | **PASS** | MIN-76 报告覆盖已发布 Preview 5（DB 记录 HTTPS `/` 577 B、`/s.js` 1963 B、WSS 25 B）；MIN-92 tracked 证据覆盖 Desktop trial 阶段（id 36 `?trusted=9 200 577B`；ws_frames 7/8） |
| O7 | Lite/Desktop 共用同一 CA、无需重装、CA/密钥/规则/历史不变量 | **PASS** | MIN-92 REPORT：四阶段 CA 指纹 `59c9fd53...`、公开 CA SHA `5742dd97...`、`ca.key`/规则哈希不变，历史保留，手机无需重装 CA；最终 Lite 阶段 id 42 `?trusted=10` 与 frames 9/10 |
| O8 | 引导文档一致性（MIUI 完整 CA 路径、旧代理缓存需重启、版本/unsigned 边界） | **PASS** | MIN-70 提交 `90ed168` 是 HEAD 祖先；`更多安全设置` 路径、重启提示、Lite 2.2.0/Preview 5 unsigned 文案均在当前 tracked 源文件/文档中 |
| O9 | 测试 profile、私钥、原始 DB/WAL、端口、手机代理恢复清理 | **PASS** | MIN-92 `final-cleanup-predelete.txt`（18788/18789/18790/19899/18888 空；shared profile 删除前清单含 `ca.key`/`history.sqlite*`/`profile.json`）；`phone-restore-state.txt`（global proxy 三个 null、`Proxy settings: NONE`、DHCP、WIFI VALIDATED）；`host-final-cleanup.txt` |
| O10 | Xiaomi 9 上 Desktop 二维码物理相机实扫 | **UNEXECUTED** | MIN-66 只验证截图解码/payload；MIN-65 验证真实 CA 页服务；MIN-76 验证 Xiaomi 9 Chrome 直接打开 Desktop CA 页并下载证书；MIN-68 Lite 验证同一手机物理扫码能力。属便利路径，非 Done 阻塞项 |
| O11 | 最终 T14 清理（删除手机用户 CA 与下载文件、宿主最终残留） | **UNEXECUTED / 范围外** | 属于 MIN-85/T14；MIN-92 明确保留手机 CA/下载物，未删除旧 CA；不得用本 closeout 签收 T14 |

**onboarding 必需项中没有 BLOCKED 项，也没有真实产品缺陷。** O11 与 T14 是后续
最终清理门禁，不是 onboarding 核心路径缺失；O10 是未执行的便利验证，不是核心
路径缺陷。

## 4. 明确排除：Gateway / 透明数据面

本 closeout **不重复也不签收** Gateway/透明旁路由、TUN/pf、WireGuard、
全流量/逐类流量覆盖或手机静态 IP/网关物理数据面验证。这些仍归
**MIN-77、MIN-86**（以及 MIN-78/T07 的物理矩阵）跟进；本报告只覆盖普通用户
显式 HTTP 代理 onboarding（公开 CA/QR 信息、用户 CA 安装、受信任
HTTPS/WSS、显式代理恢复与清理记录）。MIN-68 报告的“仍待完成”、MIN-76 的边界
和 MIN-92 的说明均与这一分工一致，不能用本 closeout 关闭 Gateway 行。

## 5. 清理证据

- **MIN-92（tracked）：** `docs/status/evidence/min92/2026-12-31-shared-trusted/evidence/`
  中的 `final-cleanup-predelete.txt`、`host-final-cleanup.txt`、
  `phone-restore-state.txt` 记录：测试监听端口 18788/18789/18790/19899/18888 空闲；
  shared profile（`ca.key`、`ca.pem`、`history.sqlite`/`-wal`/`-shm`、
  `profile.json`、`rules`）在保存证据后删除；手机全局代理三个键均为 `null`、
  `Proxy settings: NONE`、`IP assignment: DHCP`、Wi-Fi `VALIDATED`、Chrome 直连
  `?direct=1` 正常，Lite 请求计数不再增长；`/sdcard/d1_trust_dump.xml` 与
  `/sdcard/test_dump.xml` 不存在。原始 DB 中的 `key=`/`cup2key=`/`AIza…` 已脱敏为
  `[REDACTED]`。注意 `phone-restore-state.txt` 的 `dumpsys wifi` 配置对象仍打印
  旧字段 `HTTP proxy: [192.168.3.207] 18788 xl=`；同一证据中
  `Proxy settings: NONE`、三个全局代理键均为 `null`、标准 UI 显示代理=无且
  Chrome 直连正常，REPORT 说明该字段是 MIUI 配置残留、代理行为确已停用。
- **MIN-68 Lite 报告：** 恢复 Wi-Fi 代理为“无”，`settings get global http_proxy`
  为 `null`，DHCP/网关/DNS 未改；强制停止 Chrome 后直连新查询串页面正常，Lite
  数据库计数保持 `requests=16`、`ws_frames=5`。
- **MIN-76 Desktop 报告：** 恢复代理为“无”，全局代理 `null`、DHCP、网关/DNS 未改；
  Desktop 数据库计数保持 `requests=6`、`ws_frames=5`。
- **有意保留的物品：** 手机用户信任库中的 CA（旧 Lite CA 与新的共享 CA，MIN-92
  未替机主删除）及 `/sdcard/Download/` 中已下载的 `proxybot-ca*.crt`/`pb-shared.crt`
  等；这些属于最终 T14/MIN-85 的删除范围。宿主只读工件
  `/private/tmp/proxybot-dsh-d1-6b66f95-trusted/` 和
  `/private/tmp/proxybot-dsh-d1-850eba2-ca/` 按 REPORT 保留供复核，其中不含
  已删除的私钥/profile。
- 本次 closeout 自身只做 `git`/`shasum` 只读检查和新文档写入；未操作手机、ADB、
  root 或系统设置。

## 6. 残余边界与审计缺口（均不阻塞 MIN-68 Done）

1. **Desktop 物理相机实扫未执行。** 现有证据为 QR payload/URL 的主机侧解码
   （MIN-66）、公开 CA 页/证书下载主机侧真实 App 证据（MIN-65）和 Xiaomi 9
   Chrome 直接访问 Desktop 公开 CA 页（MIN-76）。若要求补齐，可做一个短的、
   用户亲手操作的 smoke，不需要 ADB/root：
   - 用已发布 Desktop Preview 5（或新的 CI trial）在主机以隔离 profile 和可达
     LAN 的 CA 端口启动，打开 Setup/Guide 的公开 CA 二维码面板；
   - 用户用 Xiaomi 9 系统相机对准主机屏幕实扫，确认浏览器打开
     `http://<主机 LAN IP>:<CA 端口>/` 公开 CA 页面并可下载 `ca.crt`；
   - 只记录页面标题/URL/公开 CA 页截图，不记录 PIN/cookie/私钥/真实流量；
   - 结束后按标准流程停止代理并恢复手机代理，不修改信任库。
   该 smoke 不是本 closeout 的前置条件；如执行，由手机机主完成物理动作。
2. **MIN-68 Lite 与 MIN-76 Desktop 原始证据不在仓库/temp。** 两个状态报告是
   tracked 文档，但引用的 `/private/tmp/proxybot-mi9-lite-20261231/evidence/` 和
   `/private/tmp/proxybot-mi9-full-20261231/evidence/` 当前不存在，且没有对应
   MANIFEST；因此无法对这两次历史原始截图/DB 摘录做哈希复核。这是证据归档
   缺口，不是产品缺陷；`6b66f95` 的 MIN-92 tracked 证据已覆盖同一 Xiaomi 9、
   同一显式代理矩阵和共享 CA。
3. **部分 MANIFEST 中的运行日志被 `.gitignore` 排除。** MIN-92 shared-trusted
   仓库内 106/112、MIN-65 仓库内 35/41；缺失项都是 `*.log`。MIN-92 原始 temp
   根目录的完整 MANIFEST 仍 112/112 通过。后续归档建议 `.gitattributes`/解除
   忽略后在仓库内提交这些日志，或重新生成不含缺失日志的 MANIFEST；不要让
   “仓库内全量校验”与“清单声称 112 文件”不一致。
4. **R1/R2 报告不在 origin/main。** 见 §2.3；无法纳入复核，也未作为证据。
5. **工具工件与提交边界。** MIN-92 的 Minimal 是 CI-only trial（run
   `52941920392`）、Desktop 是 CI-only trial（run `52941921018`），不是新的
   发布版；已发布工件为 Lite `minimal-v2.2.0` 与 Desktop Preview 5。当前 HEAD
   `236fb43` 相对 `6b66f95` 的 onboarding 相关路径除 MIN-86 Gateway UI 投影外
   无变化；若要求“当前 HEAD 新构建工件”的绝对证据，需要另行 CI trial，但按
   监督者更新后的 gate，本次不要求重复构建。
6. **MIN-84/T13 与 MIN-85/T14 仍在各自 issue。** MIN-70 文档修复已合并且当前
   源码/文档中可见；T13 的人工键盘/焦点/中文 IME/读屏等项未由本 closeout 执行。
   最终 T14 手机 CA/下载物删除与宿主残留复核属于 MIN-85，不能由本报告签收。

## 7. Done 建议

**建议将 MIN-68 置为 Done（更新后的 gate）。** 理由：

- 普通用户显式代理核心路径（Xiaomi 9 + Lite / Desktop、CA 下载与用户安装、
  受信任 HTTPS、WSS、恢复）已有报告与 MIN-92 tracked、带 MANIFEST 的真机证据；
- QR/CA 公开信息完整性（公开 CA 页、`/ca.crt`、QR payload/后端 URL、CA 哈希、
  无秘密/私钥）已有 MIN-65/min66/min67/min92 的已跟踪证据；
- 未发现真实 onboarding 缺陷；唯一附加便利验证（Desktop 物理扫码）未执行，
  但相关 URL/证书路径已在 Xiaomi 9 直接验证，且 Lite 已在同一手机完成物理实扫，
  不构成产品阻塞；
- 透明 Gateway/数据面、最终 T14 清理与 T13 人工可访问性项均在各自 issue 中，
  不属于 MIN-68 的剩余阻塞项。
