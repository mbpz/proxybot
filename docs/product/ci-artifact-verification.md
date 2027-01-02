# MIN-95 / MIN-96 打包产物实机验收（CI dry-run artifact）

状态：**CI-only 未签名 arm64 工件身份/校验 PASS；产品负责人已明确接受未签名/ad-hoc 包为 Mac Desktop 交付物，Developer ID 签名、公证与 Gatekeeper 不再是完成门禁。本文继续如实记录包为 ad-hoc/unsigned，不把它写成 notarized/stable-signed。**

> **产品负责人口径（2027-01-02）：** Mac Desktop 只需 CI 产出未签名包；后文出现的历史“签名/公证 BLOCKED”仅保留为过去门禁的事实记录，不再阻塞 MIN-96/MIN-100。未签名包中的 root helper 若因自身 Developer ID peer 校验而不可用，属于需要修复的功能实现问题。

验收时间：2027-01-01 20:18–20:30（Asia/Shanghai）
主机：macOS 27.3.1（Build 26C91），arm64；主机原有外部 `/opt/homebrew/bin/sing-box`（1.14.4，用户自行安装）与开发工具。
约束：遵守 `CLAUDE.md`/`AGENTS.md` 发布打包策略——**未运行任何本地 release build/package**；仅 `gh` 只读下载 CI 工件，在全新临时目录解包/核验/运行；未提交 git、未改 Linear；未改 main 工作区 `/Users/doug/ai/system/proxybot` 的未提交文档。

证据目录（已随本文提交到工作树）：`docs/product/evidence/min95-96/`
- `screenshots/`：29 张实机截图（打包应用 headless 渲染的真实 PNG）
- `trees/`：35 份 Rune 可访问性/元素树 JSON（含 warnings、focused、key、text）
- `logs/`：元数据、校验输出、codesign/spctl 输出、驱动日志、键盘探针日志
- `scripts/`：本次使用的驱动脚本（`live_driver.py`、`probe_keys.py`、`probe_confirm.py`、`probe_wizard.py`、`probe_wizard_full.py`）
- 原始临时目录：`/tmp/min95-96-verify-1798805913`（可丢弃；文档引用的 durable 副本在上面的证据目录）

## 1. 工件身份（真实 run / artifact）

| 项目 | 值 |
| --- | --- |
| workflow | `Desktop package dry-run (CI-only, no publish)` |
| run | **`53134189847`** — SUCCESS，event `pull_request`，head branch `dsh-15c80e2e-a041` |
| head commit | `792821c99fee51a51df5f929471fb980f13e3213`（= PR #122 原 head `792821c`） |
| run URL | https://github.com/mbpz/proxybot/actions/runs/53134189847 |
| created / updated | 2027-01-01T11:48:33Z / 2027-01-01T11:54:55Z |
| artifact 1 | `desktop-package-dryrun-macos-arm64`，id **`18399353225`**，46,425,776 bytes，created 2027-01-01T11:54:48Z，digest `sha256:330ff841ea153499e68b03e8bb89743c5e6b9cf879a2cc09bf68fcd6c2e155c0` |
| artifact 2 | `desktop-package-dryrun-supply-chain`，id **`18399446621`**，539,164 bytes，created 2027-01-01T11:49:43Z，digest `sha256:8701de7e3232c208e946bfbba9ce60fb24074a5322b2f5bb5204db133f670bc3` |
| `DRY-RUN-METADATA.json` | `kind=desktop-package-dryrun-ci-only`、`syntheticTag=desktop-v0.0.2-preview.9999`、`version=0.0.2`、`commit=792821c99fee51a51df5f929471fb980f13e3213`、`runId=53134189847`、`repository=mbpz/proxybot`、`published=false`、`tagCreated=false`、`signing=unsigned-not-notarized-workflow-artifact` |
| `RELEASE-STATUS.txt` | `tag=desktop-v0.0.2-preview.9999 version=0.0.2 commit=792821c… channel=preview preview=9999`；明确 `NOT DEVELOPER ID SIGNED, NOT NOTARIZED, NOT STAPLED, NOT GATEKEEPER-VERIFIED`、`not a stable/GA release` |
| 仓库中是否已有同 run 旧证据 | 无同名文档；`docs/product/desktop-acceptance.md` 记录的是更早 run `53125513831`（commit `e8ca18f`），**未用旧 run 冒充本次 head** |

下载命令（只读）：

```bash
TMP=/tmp/min95-96-verify-1798805913
mkdir -p "$TMP/app" "$TMP/sc"
gh run download 53134189847 -n desktop-package-dryrun-macos-arm64 -D "$TMP/app"
gh run download 53134189847 -n desktop-package-dryrun-supply-chain -D "$TMP/sc"
```

## 2. 只读校验结果

| 项目 | 命令 | 结果 |
| --- | --- | --- |
| checksum 清单 | `cd $TMP/app && shasum -a 256 -c DRY-RUN-CHECKSUMS.sha256` | **PASS**，229 条全部 `OK`，0 `FAILED`，exit 0（`logs/checksums.log`） |
| 安装归档 | `shasum -a 256 proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz` | **PASS**，`b11e8fab892fba01f0ec6a019b35deb64ab8475403c8e694173b961e7def7681`（43,999,255 bytes），与 `.sha256` sidecar 及 `release-manifest.json.archive` 一致 |
| 归档结构 | `tar -tzf … \| wc -l`；检查绝对路径/`..` | **PASS**，453 entries，无绝对路径/`..`；含 `ProxyBot.app/Contents/{Info.plist,MacOS/ProxyBot,Resources/bin/proxybot,Resources/bin/sing-box,Resources/runtime/bundled-runtime.manifest.json,Resources/licenses/**,Resources/_CodeSignature/CodeResources}` |
| release manifest 身份 | 解析 `release-manifest.json` | **PASS**：`release.tag=desktop-v0.0.2-preview.9999`、`version=0.0.2`、`preview=true`、`previewNumber=9999`、`channel=preview`、`commit=792821c99fee…`；`bundleId=com.proxybot.desktop`、`app=ProxyBot.app`、`version=0.0.2`；`signing={developerIdSigned:false,notarized:false,stapled:false,gatekeeper:false,adHocSigned:true,status:"unsigned-preview-not-notarized"}` |
| 运行时清单哈希 | `shasum -a 256 …/Resources/runtime/bundled-runtime.manifest.json` | **PASS**，`fe51cb0aa9b7f364d946bd2094931100124533ddb55f5c95fc35d4881c12aa4b` = manifest `bundle.bundledRuntime.manifestSha256` |
| `check_bundled_runtime.py verify` | `python3 desktop/scripts/check_bundled_runtime.py verify --resources-dir $TMP/extracted/ProxyBot.app/Contents/Resources --desktop-version 0.0.2` | **PASS**：`BUNDLED_RUNTIME_VERIFY_OK: components=2 arch=arm64`（`logs/runtime-verify.log`） |
| 组件 `proxybot-gateway-host` | 清单+`shasum`+`proxybot --version` | **PASS**：version `2.3.1`、arch `arm64`、bytes `10463056`、sha256 `d90d6cda480e5d75b7ec98b6cc13a7480c835c3844c8450134566c40bc3c3176`、path `Contents/Resources/bin/proxybot`、MIT；`proxybot 2.3.1` |
| 组件 `sing-box` | 清单+`shasum`+`sing-box version` | **PASS**：version `1.14.4`、revision `c005f35300ce76427dc285481ec5695f5b179cd2`、tags `with_gvisor,with_quic`、环境 `go1.26.10 darwin/arm64`、arch `arm64`、bytes `41099074`、sha256 `c2ddaa009338f7900a472eadeb6189040aa65b996a5291276bea87aa2c52e634`、path `Contents/Resources/bin/sing-box`、GPL-3.0-only；输出与清单一致 |
| GPL/第三方材料 | 解包检查 | **PASS**（随包存在）：`licenses/SING-BOX-GPL-3.0.txt`、`SING-BOX-NOTICES.md`、`SING-BOX-SOURCE-OFFER.md`、`RUNE-*`、`Inter/IBMPlexMono` 许可证、`THIRD_PARTY_*`、`sing-box-1.14.4-source.tar.gz`（checksum OK） |
| bundle 签名 | `codesign --verify --deep --strict --verbose=2 ProxyBot.app` | **PASS（仅 ad-hoc 完整性）**：`valid on disk` / `satisfies its Designated Requirement`，exit 0。`codesign -dv`: `Identifier=com.proxybot.desktop`、`Format=app bundle with Mach-O thin (arm64)`、`CodeDirectory … flags=0x2(adhoc)`、`Signature=adhoc`、`TeamIdentifier=not set`、`Sealed Resources version=2 rules=13 files=227`、`Total signatures=1` |
| Gatekeeper / 公证 | `spctl --assess --type execute --verbose=4 ProxyBot.app`；`xcrun stapler validate ProxyBot.app` | **如预期被拒（非稳定签名）**：`rejected`，exit 3；`does not have a ticket stapled to it`。`xattr` 无 quarantine 标记（仅 `com.apple.provenance`） |
| 捆绑后的实际可执行性 | 直接运行 `Contents/Resources/bin/proxybot` / `sing-box`（见 §5） | **PASS**（版本/子命令/`sing-box check` / WireGuard peer 生成均在 clean env 可执行）；真实网关拉不起（root/TUN/pf）见 §7 |

## 3. 打包应用真实启动与驱动方式

未使用 CUA：打包二进制是 Rune 应用，自带 headless 工具参数（`--snap/--tree/--size/--at/--settle`），且 `--realtime --inspect-socket PATH` 提供 newline-delimited JSON-RPC 2.0 实时检查/驱动（`hello` 返回 `protocol=rune-inspect`、`version=2`、`runeRev=fe9b5cfd5409a32d66958d3ecad4645197ae2c75`、methods `hello/windows/tree/tree.diff/a11y.audit/find/action/capture.save/snap/input/wait/clock/window.resize/window.appearance/window.foreground/record.start/record.stop/quit`）。所有截图/树都来自**解包后的真实打包 App**，不是开发树/源码测试二进制。

隔离运行环境（证明不依赖开发树/用户环境）：

```bash
env -i HOME="$WORK/home" PATH="/usr/bin:/bin:/usr/sbin:/sbin" TMPDIR="$WORK/tmp" \
  PB2_DATA_DIR="$WORK/profile" PROXYBOT_DATA_DIR="$WORK/profile" \
  PB2_BIND_LOOPBACK=1 PB2_PROXY_PORT=<free> PB2_TRANSPARENT_PORT=<free> PB2_CA_PORT=<free> PB2_WEB_PORT=0 \
  PB2_SPIKE_HEARTBEAT_MS=0 PB2_BRIDGE_REFRESH_DELAY_MS=0 PB2_WORKER_EVENT_REFRESH_MS=10 \
  PB2_SPIKE_STATUS_FILE="$WORK/status.json" \
  "$TMP/extracted/ProxyBot.app/Contents/MacOS/ProxyBot" \
  --size 920x720 --scale 1 --theme light --realtime --inspect-socket "$WORK/inspect.sock"
```

- `env -i` 环境**没有** `PROXYBOT_SINGBOX_*`/`PROXYBOT_GATEWAY_HOST_PROGRAM` 等覆盖；`PATH` 不含 `/opt/homebrew/bin`（即不含主机外部 sing-box）；`cwd=/tmp`；每个 case 使用全新临时 `PB2_DATA_DIR`（真实新建 SQLite/CA/profile）；`PB2_BIND_LOOPBACK=1` 与随机端口避免监听 LAN/占用固定端口；测试后均 `quit {"confirm":true}` 退出。
- 驱动脚本：`docs/product/evidence/min95-96/scripts/live_driver.py`（主 + 620px 窄窗）、`probe_wizard_full.py`（完整向导）、`probe_keys.py`/`probe_confirm.py`/`probe_wizard.py`（键盘路径探针）。

## 4. 结果矩阵（真实执行）

### 4.1 主窗口 920x720（`live_driver.py` + `probe_wizard_full.py`）

| 检查 | 结果 | 证据/摘要 |
| --- | --- | --- |
| 首页渲染、导航 6 项入口（首页/设备/网络活动/规则/设置/高级诊断）、目标三选项 | **PASS** | `screenshots/01-home-connected-920.png`、`trees/01-home-connected-920.json`；文本含全部入口；`page-home`/`goal-debug-web`/`goal-whole-device`/`goal-cross-network` |
| 首页初始状态 | **PASS** | `已连接`、`HTTP 代理 · 0 台设备已连接。`、`当前方式：HTTP 代理…`；未出现“需要修复安装/安装不完整”；`proxybot` 监听器真实在监听（端口连接成功） |
| 侧栏点击 → 设备/网络活动/规则/设置/高级诊断/首页 | **PASS** | 分别出现 `devices-list`、`page-traffic`、`page-rules`、`page-settings`、`gateway-page`、`page-home`；截图 `02-…`～`07-…` |
| 设置页运行时/证书状态文本 | **PASS** | 显示真实动态 CA 页面 URL（`http://192.168.3.207:<ca_port>/`）与内置运行时状态文案（`05-page-设置.png/json`） |
| 高级诊断入口 | **PASS** | `gateway-page` 含“高级诊断/复制脱敏诊断信息/高级诊断状态（真实引擎查询）”等（`06-page-高级诊断.png/json`） |
| 布局溢出检查（920） | **FAIL（问题 P1）** | 首页树 warnings：`overflow: …/home-goal-card/goal-whole-device/#0 32.0pt past its parent`；截图可见第二项目标文案超出卡片右边界 |
| Cmd+2 → 设备 | **PASS** | `devices-list` |
| Cmd+3 → 网络活动 | **PASS** | `page-traffic` |
| Cmd+4 → 规则 | **PASS** | `page-rules` |
| Cmd+5 → 设置 | **PASS** | `page-settings` |
| Cmd+6 → 高级诊断 | **PASS** | `gateway-page` |
| Cmd+1 → 首页 | **PASS** | `page-home`（`cmd:true` 即 macOS Command，Rune 映射 `Key::Command`；物理 Control 在 macOS 按设计不绑定） |
| 确认框打开（`danger-clear-button`） | **PASS** | `confirm-modal` 出现，标题“确认清除全部流量？”（`20-confirm-open.png/json`） |
| 确认框 Escape 取消 | **PASS** | `confirm-modal` 消失（`trees/21-confirm-escaped.json`；原临时目录） |
| 确认框初始焦点/焦点陷阱 | **FAIL（问题 P2）** | 打开后 `focused=['danger-clear-button']`（背景触发按钮）；Tab 顺序：`danger-clear-button → guide-prompt-open → guide-prompt-dismiss → traffic-filter-q → traffic-filter-host → traffic-filter-path → traffic-filter-app → traffic-filter-method → traffic-filter-status → traffic-filter-source → traffic-apply-filter → traffic-reset-filter → draft-input → copy-button → paste-button → traffic-load-older-button → confirm-cancel → confirm-confirm`，第 17 次 Tab 才到按钮（`trees/22-confirm-tab-sequence.json`、`logs/…`） |
| 确认框 Enter 激活按钮 | **FAIL（问题 P3）** | 焦点在 `confirm-confirm` 时发送 `Enter`：`confirm-modal` 仍在、焦点仍在（`trees/23-confirm-after-enter.json`）；焦点在 `confirm-cancel` 时 `Enter` 同样无效（`trees/72-confirm-cancel-enter.json`、`logs/probe-confirm.log`） |
| 确认框 Space 激活按钮 | **PASS** | 焦点在 `confirm-confirm` 时发送空格字符键（`"name":" "`）：弹窗关闭，出现 `清除流量完成：流量已清除` toast（`24-confirm-after-space.png/json`）——真实完成 ClearCaptures 操作 |
| 首页“停止并恢复” | **PASS** | 点击 `product-primary-stop` 后出现“已停止”“已停止，网络设置已恢复。”，主按钮变为 `product-primary-restart`；`status.json` connection=`已断开`（`31-home-stopped.png/json`） |
| 停止后监听器关闭 | **PASS** | 对 `127.0.0.1:<proxy_port>` 连接失败（停止前成功） |
| 首页“重新开始/恢复” | **PASS** | 点击 `product-primary-restart` 后恢复“已连接”，监听端口重新可连接（`32-home-restarted.png/json`） |
| 向导打开（`guide-button`） | **PASS** | `wizard-modal`，`第 1/4 步`，含 `wizard-title/summary/close-button/pause/retry/scroll/sensitive-notice/http-step-1` 等（`40-wizard-step1-open.png/json`） |
| 向导 Escape 关闭 | **PASS** | `wizard-modal` 消失，`guide-prompt` 仍在（`trees/41-wizard-escaped.json`） |
| 向导 Tab 焦点路径 | **PASS（可到达，但初始不落焦）** | Tab 顺序 `wizard-close-button → wizard-device-android → wizard-device-ios → wizard-device-macos → wizard-device-windows → wizard-pause → wizard-retry → wizard-primary → wizard-footer-close-button → wizard-close-button`（`logs/probe-wizard.log`、`probe-keys.log`） |
| 向导 Enter 激活 `wizard-primary` | **FAIL（问题 P3）** | 焦点在 `wizard-primary` 时 `Enter` 后仍是当前步骤（`trees/71-wizard-keyboard-enter.json`；probe 中 step 1→2 未发生、`probe-wizard.log`） |
| 向导 Space 激活 `wizard-primary` step 1→2 | **PASS** | 第 2/4 步“设置设备”（`90-wizard-step2.png/json`） |
| 向导设备选择 `wizard-device-ios` + Space step 2→3 | **PASS** | 第 3/4 步“测试连接”（`91-wizard-step3.png/json`） |
| 向导暂停/继续 | **PASS** | `wizard-pause` → `wizard-resume` 出现 → 点击后 `wizard-pause` 恢复 |
| 向导“测试连接”启动（`wizard-test-primary`） | **PASS** | 生成唯一测试地址 `http://example.com/proxybot-test-<nonce>`；树含“请在设备上打开测试地址：…”（`92-wizard-test-running.png/json`） |
| 真实连接测试通过 | **PASS** | 脚本经打包应用真实代理监听 `127.0.0.1:<proxy_port>` 发送 `GET http://example.com/proxybot-test-…`（Host: example.com）；应用捕获到精确 host/path 后显示“测试连接：已通过（观察到 1 条请求）”“测试连接通过：已捕获测试地址 1 次”，`wizard-step-done` 出现（`93-wizard-test-passed.png/json`、`wizard-results.json`） |
| 向导 step 3→4（`wizard-step-done` Space） | **PASS** | 第 4/4 步“停止并恢复”（`94-wizard-step4.png/json`） |
| 向导 step 4 停止并恢复（`wizard-stop-primary`） | **PASS** | 出现“已停止/已停止，网络设置已恢复。”，首页主按钮 `product-primary-restart`（`95-wizard-step4-stopped.png/json`） |
| 向导“完成”（step 4 → finished）与关闭 | **PASS** | 出现“接入向导已完成”/四步“已完成”，`wizard-finish` 出现；激活后弹窗关闭（`96-wizard-finished.png/json`、`wizard-results.json`） |
| 向导结束后从首页重新开始服务 | **PASS** | `product-primary-restart` → 已连接 + 监听端口恢复（`97-home-restored-after-wizard.png/json`） |
| 驱动脚本记录 | 70 checks：64 PASS / 3 FAIL / 3 WARN（其中 63 PASS 的导向检查由 `wizard_results.json` 的 13/13 PASS 覆盖；`results-main-narrow.json` 里的“connection test starts… FAIL”是主驱动在 Enter 无效后仍停在 step 2 导致 `wizard-test-primary` 缺失，**不是产品缺陷**，由 `probe_wizard_full.py` 真实完成 step 3/4 验证） |

### 4.2 620px 窄窗（`App("narrow","620x720")`，同一打包二进制）

| 检查 | 结果 | 证据/摘要 |
| --- | --- | --- |
| 620x720 首页渲染 | **PASS（可见）** | `nav-home/devices/activity/rules/settings/advanced`、`page-home` 均存在（`60-narrow-home-620.png/json`） |
| 620x720 首页无溢出 | **FAIL（问题 P1，更严重）** | 树 warnings：`goal-debug-web 108.4pt past its parent`、`goal-whole-device 272.0pt past its parent`、`goal-cross-network 181.2pt past its parent`；截图可见三项目标文案横向溢出卡片 |
| 620 设备/网络活动/规则/设置/高级诊断 | **PASS** | 各页面可见、warnings 为空（`61-narrow-*.png/json`） |
| 620 向导可读（`guide-button`） | **PASS（内容可读）** | `wizard-modal` + `wizard-scroll` + 第 1/4 步 + 四步文案；warnings 仅来自背景首页目标卡（非向导）——`62-narrow-wizard.png/json` |
| 620 向导 Escape 关闭 | **PASS** | `wizard-modal` 消失 |
| 620 确认框打开/Escape 取消 | **PASS** | `confirm-modal` 出现消失；无 warnings（`63-narrow-confirm.png/json`） |

### 4.3 内置 host sidecar / sing-box / WireGuard 资源（打包环境，clean env）

| 检查 | 结果 | 命令/输出摘要 |
| --- | --- | --- |
| 资源定位 | **PASS（源码+实机双重证据）** | 实机：打包 App 在 clean env/无外部 sing-box 的 PATH 下仍报告已就绪（首页非“安装不完整”）；源码：`desktop/src/bundled_runtime.rs` 的 `RuntimeLocation::from_executable` 取 `current_exe` 的 `Contents/Resources`，默认 `RuntimeOverrides::none()` 不读环境变量/PATH（`RuntimeOverrides` 仅测试注入）；`runtime/bundled-runtime.manifest.json` 的 `pathsRelativeTo=Contents/Resources` |
| 内置 sidecar 版本/帮助 | **PASS** | `env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/proxybot" --version` → `proxybot 2.3.1`，exit 0；`--help` 列出 `start/gateway/version/uninstall/update/list`；`list` 输出版本命令参考 |
| sidecar Gateway/WireGuard 子命令 | **PASS** | `gateway --help` 列出 `start/stop/install-service/uninstall-service/peer/doctor/status`；`gateway wireguard-daemon --help` 成功：`Internal: foreground Rust WireGuard daemon`，选项 `--state/--handoff/--dns-upstream/--bind/--block-quic`；`gateway peer add … --qr none --state <tmp>/peers.json` 在临时目录真实生成 WireGuard peer 状态（schema_version/server_key_generation/config/server_private_key/peers，856 bytes；**输出含私钥材料，未写入文档，临时目录已删除**） |
| WireGuard 资源归属 | **PASS** | 包内**没有**独立 `wireguard-go`/`wg` 可执行文件；manifest 明确 `proxybot-gateway-host` 的 `provides` 含 `wireguard-daemon`；WireGuard daemon 由内置 sidecar `gateway wireguard-daemon` 提供（Rust 原生实现）；`gateway doctor --transport wireguard`（只读 preflight）显示 uid 501 无需 root（`root is not required for WireGuard Release Candidate opt-in`），仅因测试机未初始化 peer 状态而 BLOCKED |
| 内置 sidecar `gateway doctor`（只读 preflight） | **PASS（如实报告 BLOCKED）** | 默认 SingBox 后端：`overall: BLOCKED`，`root privilege` BLOCKED、`local capture proxy` BLOCKED、`TUN interface utun6 already exists` WARN、pf/network UNKNOWN；`external sing-box binary` 发现 `/opt/homebrew/bin/sing-box`（注意：这是**独立运行 sidecar**的 legacy 路径；Desktop 通过 `gateway_control_provider` 显式把内置 `Contents/Resources/bin/sing-box` 传给 sidecar`gateway supervise --singbox`，源码 `desktop/src/engine_backend.rs:1446-1475` 与 `crates/proxybot-engine/src/gateway/run.rs:1173`） |
| 内置 sing-box 版本 | **PASS** | `env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/sing-box" version` → `sing-box version 1.14.4`、`Environment: go1.26.10 darwin/arm64`、`Tags: with_gvisor,with_quic`、`Revision: c005f35300ce76427dc285481ec5695f5b179cd2`；`otool -L` 仅系统库（libSystem/libresolv/CoreFoundation/Security） |
| 内置 sing-box `check` | **PASS** | 最小配置（direct inbound 127.0.0.1:15353 + direct outbound）`env -i HOME=$W PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/sing-box" check -c config.json` → exit 0，无错误 |
| 外部依赖负向验证（关键） | **PASS** | 复制已解包 App 到临时目录，**仅删除副本里的 `Contents/Resources/bin/sing-box`**，保留内置 sidecar；主机 `/opt/homebrew/bin/sing-box` 仍在且第二次运行 PATH 特意包含 `/opt/homebrew/bin:/usr/local/bin`。结果两份运行都显示：`home-status-label=部分可用`、`home-issue=安装不完整，需要修复安装。 下一步：修复安装或重新安装`、`product-primary-repair`（`negative-missing-bundled-singbox*.png/json`）——**证明打包应用不回退到 PATH/主机外部 sing-box** |
| 环境变量覆盖 | **PASS（未使用）** | clean env 下未设置 `PROXYBOT_SINGBOX_*`/`PROXYBOT_GATEWAY_HOST_PROGRAM`；`PB2_*` 仅用于测试隔离（数据目录/端口/loopback/状态文件），不属于产品运行时资源定位 |

### 4.4 未执行/受限项

| 项目 | 状态 | 原因 |
| --- | --- | --- |
| 真实 sing-box 透明网关启动（root + TUN/pf + `gateway start --transport singbox`） | **UNEXECUTED / BLOCKED** | 需要 root/TUN/pf/LaunchDaemon，会改动主机网络；`gateway doctor` 如实报告 `root privilege BLOCKED`；本次只验证二进制存在/可执行/`check`/打包应用 runtime 就绪。未以版本命令或 doctor 冒充真实启动 |
| WireGuard daemon 真实监听/握手/手机 VPN 流量 | **UNEXECUTED / BLOCKED** | 需真实 peer 配置、手机 WireGuard 客户端与握手；仅验证 sidecar `wireguard-daemon` 子命令/帮助、`peer add` 资源生成可执行、doctor 只读 preflight（返回未初始化 peer 状态 BLOCKED） |
| 真实系统授权（SMAppService/Authorization Services）、LaunchDaemon 安装/卸载 | **BLOCKED** | 已知构建未链接系统授权；本次未执行特权操作（见 `docs/product/desktop-acceptance.md`） |
| 真实手机/浏览器 HTTP 代理 + 安装信任 CA + HTTPS 解密旅程 | **UNEXECUTED** | 需要第二设备/浏览器与用户信任操作；本次仅通过打包代理监听发送测试请求验证连接测试捕获 |
| Windows 打包产物 | **未提供** | 本 workflow 不产出 Windows Preview artifact（manifest `platforms.windows.artifact=null`） |
| Developer ID 签名/公证/stapler/Gatekeeper 通过 | **BLOCKED（非本任务可解）** | 无 Apple 凭据；dry-run 为 ad-hoc；`spctl` rejected、无 stapler ticket 已如实记录 |
| 干净 macOS（无开发工具/无外部 sing-box）整机用户旅程 | **部分等价** | 本次用 `env -i` + 最小 PATH + cwd=/tmp + 临时 profile 隔离模拟，且主机仍有开发工具/外部 sing-box；严格干净机器验收仍待独立环境 |

## 5. 打包应用中的组件定位/调用路径（源码核对）

- `desktop/src/bundled_runtime.rs`：`GATEWAY_HOST_RELATIVE_PATH="bin/proxybot"`、`SINGBOX_RELATIVE_PATH="bin/sing-box"`、`RUNTIME_MANIFEST_RELATIVE_PATH="runtime/bundled-runtime.manifest.json"`；`RuntimeLocation::from_executable` 从 `current_exe()` 向上取 `Contents/Resources`；`resolve_installed_runtime` 校验 manifest schema/platform/arch/components（文件存在/常规/可执行/架构/大小/sha256/许可证/版本探针）；`RuntimeOverrides::none()` 默认路径不读环境变量、设置或用户输入。仅当副本缺少内置组件时报告 `安装不完整，需要修复安装。`（`INSTALL_INCOMPLETE_MESSAGE`）。
- `desktop/src/engine_backend.rs`（仅核对，未改）：`gateway_control_provider` 的 `Start` 先用 `resolve_gateway_host_program` / `resolve_singbox_program` 取得内置路径（失败即 `安装不完整`），再把 `singbox: Some(singbox)` 传给 engine；`d5_gateway_doctor` 也把 `Some(bundled sing-box)` 传给 doctor。WireGuard 使用 `wireguard_options_for_profile` 的 `data_dir/wireguard/peers.json` 与内置 `host_program`。
- `crates/proxybot-engine/src/gateway/run.rs`：启动 supervisor 命令为 `host_program gateway supervise --instance … --singbox <explicit bundled path>`；`find_singbox(explicit)` 仅在未给显式路径时才走 PATH/`PROXYBOT_SINGBOX_BIN`/legacy 位置（Desktop 正常路径总是显式传入）。这就是负向验证中删除内置 sing-box 后 Desktop 不会使用 `/opt/homebrew/bin/sing-box` 的原因。
- `crates/proxybot-engine/src/gateway/wireguard_daemon.rs`：WireGuard daemon 由内置 sidecar 的 `gateway wireguard-daemon` 子命令承载（`README`/帮助：`Internal: foreground Rust WireGuard daemon`，`--state <STATE>` 等）；包内无独立 wg 二进制。

## 6. 发现的产品问题（3 个，已实机复现；文档先记录，源码修复见 §8）

### P1 — 首页目标选择卡片文案在 920/620 宽横向溢出

- 控件 selector：`app-root/app-body/main-content/page-home/home-goal-card/goal-debug-web/#0`、`…/goal-whole-device/#0`、`…/goal-cross-network/#0`（按钮 key `goal-debug-web` / `goal-whole-device` / `goal-cross-network`，容器 `home-goal-card`）
- 复现：打包 App clean env 启动 `--size 920x720` 或 `--size 620x720` 首页；读取 `--tree`/inspect `tree` 的 `warnings` 与截图。
- 实际：
  - 920x720：`goal-whole-device` 文本子节点 `32.0pt past its parent`（截图 `screenshots/01-home-connected-920.png` 可见第二项目标文案超出卡片右边界）。
  - 620x720：`goal-debug-web` `108.4pt`、`goal-whole-device` `272.0pt`、`goal-cross-network` `181.2pt` past its parent（`screenshots/60-narrow-home-620.png`、`trees/60-narrow-home-620.json`）。
  - 页面其它部分（设备/网络活动/规则/设置/高级诊断）在 920/620 均无 warnings。
- 期望：三项目标文案在 920 与 620 宽度都在卡片内自动换行/裁切合理，不产生水平溢出（树 `warnings` 不含 `home-goal-card` 溢出），完整可访问标签保留；不能以截断丢文案或改窄窗阈值规避。

### P2 — 确认弹窗没有焦点陷阱，初始焦点不在弹窗内（Tab 穿透背景）

- 控件 selector：`danger-clear-button`（触发）、`confirm-modal`、`confirm-scrim`、`confirm-cancel`、`confirm-confirm`
- 复现：网络活动页点击 `danger-clear-button` 打开确认框；inspect `tree` 查看 `focused`；连续发送 `Tab`。
- 实际：打开后 `focused=['danger-clear-button']`（背景触发按钮）；Tab 顺序先遍历背景/页面控件：`guide-prompt-open → guide-prompt-dismiss → traffic-filter-q → traffic-filter-host → traffic-filter-path → traffic-filter-app → traffic-filter-method → traffic-filter-status → traffic-filter-source → traffic-apply-filter → traffic-reset-filter → draft-input → copy-button → paste-button → traffic-load-older-button`，第 17 次 Tab 才到 `confirm-cancel`，第 18 次到 `confirm-confirm`（`trees/22-confirm-tab-sequence.json`、`logs/probe-confirm.log`）。Escape 取消正常。
- 期望：确认框打开时初始焦点落入弹窗内安全按钮（建议 `confirm-cancel`，危险确认不应默认焦点）；Tab/Shift+Tab 只在弹窗内可聚焦控件间循环（或至少背景控件 inert/不可聚焦、不被 Tab 到达）；Escape 仍取消；关闭后焦点回到触发按钮；`role=dialog`/`label` 保持可访问性语义。向导模态也应保持焦点在弹窗内且 Tab 从弹窗首控件开始（当前向导首 Tab 到 `wizard-close-button`，属于可接受但可顺手验证焦点不穿透背景）。

### P3 — 确认框与向导按钮 Enter 不激活（Space/点击可用；Escape 正常）

- 控件 selector：`confirm-cancel`、`confirm-confirm`、`wizard-primary`、`wizard-step-done`、`wizard-finish`（以及向导关闭按钮等同类按钮）
- 复现：用 Rune inspect-socket `input` 发送
  - `{"type":"key","name":"Enter"}`（映射 `Key::Enter`）给当前聚焦按钮
  - 对照 `{"type":"key","name":" "}`（映射 `Key::Text(" ")`，空格）
- 实际：
  - 焦点在 `confirm-cancel` 时 `Enter`：`confirm-modal` 仍在、焦点仍在（`trees/72-confirm-cancel-enter.json`、`logs/probe-confirm.log`）。
  - 焦点在 `confirm-confirm` 时 `Enter`：`confirm-modal` 仍在、焦点仍在（`trees/23-confirm-after-enter.json`、`logs/probe-confirm.log`）；同样焦点下空格键关闭弹窗并真实完成清除（toast `清除流量完成：流量已清除`，`screenshots/24-confirm-after-space.png`、`trees/24-confirm-after-space.json`）。
  - 焦点在 `wizard-primary` 时 `Enter`：向导停留当前步骤（`trees/71-wizard-keyboard-enter.json`、`logs/probe-wizard.log`）；空格键正常：step 1→2（`screenshots/90-wizard-step2.png`）、step 2→3（`91-wizard-step3.png`）、step 3→4（`94-wizard-step4.png`）、step 4→完成（`96-wizard-finished.png`），全部 PASS（`wizard-results.json` 13/13）。
  - Escape 行为正常：确认框 Escape 取消（`21-confirm-escaped`）、向导 Escape 关闭（`41-wizard-escaped`、窄窗 `63`/`62` 探针）。
- 期望：与空格/点击一致，**Enter 与 Space 都能激活当前聚焦的按钮**（确认框确认/取消、向导 primary/step-done/finish/close 等）；Escape 保持取消/关闭，不触发确认；焦点可见样式、键盘顺序保持一致；补自动化回归测试覆盖 Enter 与 Space 两条路径。若根因在 Rune 默认 `on_press` 仅响应空格文本键而不响应 `Key::Enter`，应在应用层为模态/向导/按钮的键盘激活补 Enter（并保留 Space 默认行为），不要只改测试规避。

> 备注：本次 Enter/Space 是通过 Rune `--inspect-socket` 合成键事件驱动（`Key::Enter` / `Key::Text(" ")`），与打包二进制真实窗口/原生键盘共用同一 Rune runtime 输入路径；修复后应在新 CI dry-run 工件上再用同样脚本 + 可行时真实窗口/CUA 物理键盘复验，不能用旧工件冒充修复后结果。

## 7. 复现与校验命令（汇总）

```bash
# 工件（只读）
gh run view 53134189847 --json name,headSha,conclusion,event,headBranch,createdAt,updatedAt,url
gh api repos/{owner}/{repo}/actions/runs/53134189847/artifacts
gh run download 53134189847 -n desktop-package-dryrun-macos-arm64 -D /tmp/min95-96-verify-1798805913/app
gh run download 53134189847 -n desktop-package-dryrun-supply-chain -D /tmp/min95-96-verify-1798805913/sc
cd /tmp/min95-96-verify-1798805913/app
shasum -a 256 -c DRY-RUN-CHECKSUMS.sha256
mkdir -p ../extracted && tar -xzf proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz -C ../extracted
python3 desktop/scripts/check_bundled_runtime.py verify --resources-dir ../extracted/ProxyBot.app/Contents/Resources --desktop-version 0.0.2
codesign --verify --deep --strict --verbose=2 ../extracted/ProxyBot.app
codesign -dv --verbose=4 ../extracted/ProxyBot.app
spctl --assess --type execute --verbose=4 ../extracted/ProxyBot.app   # rejected（ad-hoc）
xcrun stapler validate ../extracted/ProxyBot.app                     # no ticket

# 组件
APP=/tmp/min95-96-verify-1798805913/extracted/ProxyBot.app
env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/proxybot" --version
env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/proxybot" gateway --help
env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/proxybot" gateway wireguard-daemon --help
env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/sing-box" version
env -i HOME=/tmp PATH=/usr/bin:/bin "$APP/Contents/Resources/bin/sing-box" check -c <minimal-config.json>

# 实机驱动（详见 docs/product/evidence/min95-96/scripts/*.py）
python3 docs/product/evidence/min95-96/scripts/live_driver.py
python3 docs/product/evidence/min95-96/scripts/probe_wizard_full.py
python3 docs/product/evidence/min95-96/scripts/probe_keys.py
python3 docs/product/evidence/min95-96/scripts/probe_confirm.py
python3 docs/product/evidence/min95-96/scripts/probe_wizard.py
```

脚本内 `BIN=/tmp/min95-96-verify-1798805913/extracted/ProxyBot.app/Contents/MacOS/ProxyBot`，输出写 `/tmp/min95-96-verify-1798805913/live/out`；本次运行后已复制全部证据到 `docs/product/evidence/min95-96/`。旧工件随后会被 CI artifact retention（7 天）清理，本文的元数据/哈希/文本树副本保留在仓库文档中。

## 8. 源码修复与回归（修复本文 §6 问题；不改变上述工件证据）

修复状态：**源代码已修复并通过 desktop 定向单元测试（见下）；真实打包 App 复验待推送后新的 CI dry-run 工件，绝不用旧工件 `53134189847` 冒充修复后结果。**

（本节在修复完成后由本轮补充：修改文件、根因、回归测试命令与结果、仍待新 CI 工件复验的项。工件身份/矩阵保持上文章节不变。）

### 8.1 修改文件（仅本轮修复相关）

| 文件 | 改动 |
| --- | --- |
| `desktop/src/components.rs` | `view(state, cx)` 首行调用 `cx.press_on_return()`：Rune 在 AppKit 默认下 Return 只走窗口默认按钮、Space 才按聚焦控件；开启后所有聚焦的 `on_press` 控件（含确认框、向导按钮）按 WAI-ARIA Button 模式由 Enter/Return 激活，文本输入/`on_key` 消费 Return 的优先级保持不变。首页目标按钮由 `el()` 改为 `col()` 并给按钮/文本加 `.w_full().min_w(0.0)` 约束，使长文案在卡片宽度内换行。 |
| `desktop/src/dialogs.rs` | 确认弹窗改用 Rune 原生 `.modal(false, |s| s.cancel_dialog())`：打开后初始焦点落在带 `.autofocus()` 的安全按钮 `confirm-cancel`，Tab/Shift+Tab 被限制在弹窗内，背景 inert；Escape 由 modal 的 dismiss 回调取消（等价旧 `on_key` Escape）；移除旧的局部 `on_key` Escape 处理。`confirm-cancel`/`confirm-confirm` 显式加 `.press_on_return()`（与窗口级设置一致，防止单独渲染时丢失）。 |
| `desktop/src/tests.rs` | 新增 3 个回归测试（见 8.2）。 |
| `docs/product/ci-artifact-verification.md`、`docs/product/evidence/min95-96/**` | 本次实机验收证据与修复记录（非产品运行时文件）。 |

未修改：`desktop/src/host_service.rs`、`desktop/Cargo.toml`、`desktop/src/engine_backend.rs`、`.github/scripts/**`、`.github/workflows/**`、`.github` 下任何文件（工作树中存在的其它未提交改动来自其它并行任务，不属于本轮修改）。未运行本地 release build/package；未提交 git。

### 8.2 回归测试与结果

新增测试（`desktop/src/tests.rs`）：

1. `home_goal_cards_wrap_without_horizontal_overflow_at_regular_and_narrow_widths`：真实 engine headless，920x720 与 620x720 下断言首页 `home-goal-card` 无 overflow warning，且三个 `goal-*` 按钮及其文本子节点矩形都在卡片/按钮内（与打包 App 复现条件一致）。
2. `confirm_dialog_autofocus_traps_focus_and_enter_activates_buttons`：打开确认框后断言初始焦点 `confirm-cancel`；Tab 循环 `confirm-cancel → confirm-confirm → confirm-cancel` 不穿透背景；Escape 取消并恢复焦点到 `danger-clear-button`；Enter 在 Cancel 上取消、在 Confirm 上确认并完成 ClearTraffic；空格仍可确认。
3. `wizard_buttons_activate_on_enter_and_space_while_escape_still_closes`：向导打开后 Tab 聚焦 `wizard-primary`，Enter 推进 step 1→2（与 Space 一致）；Space 继续推进 step 2→3；Escape 关闭向导；重新打开后 Enter 在 `wizard-close-button` 上关闭向导。

命令与结果（本机，2027-01-01；仅 debug/unit test，不是 release 构建）：

```bash
cargo fmt --manifest-path desktop/Cargo.toml --check          # exit 0
cargo test --locked --manifest-path desktop/Cargo.toml <每个新测试名>   # 3/3 PASS
cargo test --locked --manifest-path desktop/Cargo.toml        # 55 passed + 183 passed + 8 passed = 246，0 failed
```

- 新测试：3 passed / 0 failed（`logs/regression-new-tests.log`）。
- 全量 desktop 测试：`test result: ok. 55 passed`（helper bin）、`183 passed`（main bin，含新增 3 项）、`8 passed`（d5_model_harness），0 failed（`logs/desktop-full-tests.log`）。
- 注意：该工作树同时存在其它并行任务的未提交改动（`desktop/src/app.rs`、`desktop/src/host_service.rs`、`desktop/src/bin/`、`desktop/src/helper_server.rs`、`desktop/Cargo.toml`、`crates/proxybot-engine/src/gateway/helper_service.rs`、`.github/**`）；上述测试在这份共享工作树当前状态上运行，新增修复仅位于 `components.rs`/`dialogs.rs`/`tests.rs` 的上述 hunk。若后续审查需要隔离验证，应以本轮改动单独重放/推送后 CI 结果为准。

### 8.3 修复后的真实打包 App 复验状态

**UNEXECUTED（待新 CI 工件）**：本轮没有在本地构建/打包，也没有用修复前旧工件 `53134189847` 冒充修复后结果。待本分支推送后由 CI 生成新的 dry-run artifact（新 run / 新 artifact id / 新 checksum），再按 §3–§5 相同 clean-env + `--realtime --inspect-socket` 驱动复验：
- 920/620 首页 `home-goal-card` warnings 为空、截图无截断；
- 确认框打开后 `focused=['confirm-cancel']`，Tab 只在 `confirm-cancel`/`confirm-confirm` 循环，Escape 取消且焦点回 `danger-clear-button`；
- `Enter`（`Key::Enter`）在 `confirm-cancel`/`confirm-confirm`/`wizard-primary`/`wizard-close-button` 上与 Space/点击结果一致；Space 仍可用；Escape 仍取消/关闭；
- 其余 §4 矩阵（导航、Cmd+1..6、620 窄窗、向导全流程、停止恢复、内置运行时正/负向验证）回归无变化。

修复证据（`git diff` 说明）：`components.rs` 两处（`view` 增加 `cx.press_on_return()`；首页目标按钮改为 `col()` + `.min_w(0.0)`/文本 `.w_full().min_w(0.0)`）；`dialogs.rs`（`.modal(false, …)` + cancel `.autofocus()`/`.press_on_return()` + confirm `.press_on_return()`，移除旧局部 Escape `on_key`）；`tests.rs` 追加三个回归测试。

## 9. 第 4 轮新工件复验（run 53139436613，head f3ecc50）

状态：**新 CI dry-run 工件已下载并复验——打包应用实机 40/40 PASS；第 3 轮记录的 P1/P2/P3 全部实测修复；新增 helper 打包/签名/行为检查 PASS；正式 Developer ID 签名/公证仍 BLOCKED（仍为 ad-hoc dry-run artifact）。**
验收时间：2027-01-01 21:05–21:20（Asia/Shanghai）；主机同 §1（macOS 27.3.1 Build 26C91 arm64）。仍遵守 CI-only 策略：未本地构建/打包、未改源码、未提交 git、未注册 launchd/授权；只读下载新 artifact 到全新 `/tmp/min95-96-round4-1798808760`（与第 3 轮目录完全独立），证据保存在 `docs/product/evidence/min95-96-round4/`。

### 9.1 新工件身份与校验

| 项目 | 值 |
| --- | --- |
| workflow / run | `Desktop package dry-run (CI-only, no publish)` / **`53139436613`** — SUCCESS，event `workflow_dispatch`，branch `dsh-continue-min93` |
| head commit | `f3ecc507a1819ede0bf9425e1ff85578840abbbd`（`fix(desktop): wrap goal cards and make modal keyboard navigation accessible`，含 `fc381a3` helper 集成） |
| created / updated | 2027-01-01T12:37:08Z / 2027-01-01T13:05:16Z |
| run URL | https://github.com/mbpz/proxybot/actions/runs/53139436613 |
| artifact 1 | `desktop-package-dryrun-macos-arm64`，id **`18402162874`**，**47,412,028 bytes**，created 2027-01-01T13:04:30Z，digest `sha256:a309fd34603cea603f8a07dd86810bd7863d3b84ca36367d53f3867167bf854b` |
| artifact 2 | `desktop-package-dryrun-supply-chain`，id **`18401309918`**，539,164 bytes，created 2027-01-01T12:38:17Z，digest `sha256:b68ba2966909f2b7a47621ff439ab16f13d5427c612f7f5684650065888f792d` |
| `DRY-RUN-METADATA.json` | `kind=desktop-package-dryrun-ci-only`、`syntheticTag=desktop-v0.0.2-preview.9999`、`version=0.0.2`、`commit=f3ecc507a1819ede0bf9425e1ff85578840abbbd`、`runId=53139436613`、`published=false`、`tagCreated=false`、`signing=unsigned-not-notarized-workflow-artifact` |
| `RELEASE-STATUS.txt` | 仍标注 UNSIGNED PREVIEW（ad-hoc integrity only）、`NOT DEVELOPER ID SIGNED/NOT NOTARIZED/NOT STAPLED/NOT GATEKEEPER-VERIFIED`；`tag=desktop-v0.0.2-preview.9999 version=0.0.2 commit=f3ecc50…` |
| checksum | `shasum -a 256 -c DRY-RUN-CHECKSUMS.sha256` → **229/229 OK，0 FAILED**，exit 0（`logs/checksums.log`） |
| 安装归档 | `proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz`，44,984,136 bytes，SHA-256 **`c98749ef6267c3894326b013f38901f0e4cf55187f5fe83d32d17011a4fdd197`**（与 `.sha256` sidecar、`release-manifest.json.archive` 一致） |
| 归档结构 | 455 entries（上轮 453：新增 helper 可执行文件 + LaunchDaemons plist），无绝对路径/`..` |
| release-manifest | `release={tag:desktop-v0.0.2-preview.9999, version:0.0.2, preview:true, previewNumber:9999, channel:preview, commit:f3ecc507…}`；`bundle.bundledRuntime.manifestSha256=f8f6ce200b28df8f9d8ac1c92edbd7b6f387c2183ef984c39da85c9f71bfbc9d`（与解包文件 `shasum` 一致）；`signing.developerIdSigned=false/notarized=false/stapled=false/gatekeeper=false/adHocSigned=true` |
| 运行时组件（清单） | `proxybot-gateway-host` v2.3.1、arm64、bytes **10,463,040**、sha256 **`0e07b1c724936d27201f3cc75b004f701a5440d42ff293fef18ac24014b2e675`**（上轮 d90d6cda…，本轮因 helper 集成重建而变）；`sing-box` 1.14.4 revision `c005f35300ce76427dc285481ec5695f5b179cd2` tags `with_gvisor,with_quic`、arm64、bytes 41,099,074、sha256 `c2ddaa009338f7900a472eadeb6189040aa65b996a5291276bea87aa2c52e634`（与上轮相同）。`shasum` 实测与清单均一致 |
| 运行时验证 | `python3 desktop/scripts/check_bundled_runtime.py verify --resources-dir .../Resources --desktop-version 0.0.2` → **`BUNDLED_RUNTIME_VERIFY_OK: components=2 arch=arm64`**（`logs/runtime-verify.log`） |
| 新 helper 身份 | `bundle.helperProgram={kind:"bundled-privileged-helper", path:"ProxyBot.app/Contents/Library/HelperTools/ProxyBotHelper", bytes:2327792, executable:true, sha256:"8784756429a9339babf0c1317d5756a8c97232084ad139bdcc3dbba5267126c0", plistPath:"ProxyBot.app/Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist", plistBytes:717, plistSha256:"fa7be707fb66ae086b82ef53aff18cb7e97b7d5fe7278e841c5abec0ed331d42"}`；实测文件 sha256/大小与 `files` 列表一致（455 files） |

### 9.2 新增 helper 打包、签名与行为

| 检查 | 结果 | 证据/摘要 |
| --- | --- | --- |
| `Contents/Library/HelperTools/ProxyBotHelper` 存在/可执行/arm64 | **PASS** | `ls -la` 显示 `-rwxr-xr-x`、2,327,792 bytes；`file` = `Mach-O 64-bit executable arm64`；sha256 `8784756429…` |
| `Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist` 存在/合法 | **PASS** | 717 bytes；`plutil -p` 成功：`Label=com.proxybot.desktop.helper`、`BundleProgram=Contents/Library/HelperTools/ProxyBotHelper`、`RunAtLoad=true`、`KeepAlive=true`、`ProcessType=Interactive`、`StandardOutPath/StandardErrorPath=/Library/Logs/ProxyBot/helper.log`、`ThrottleInterval=5`；sha256 `fa7be707…` 与 manifest 一致（`logs/helper-plist.txt`） |
| 整包 ad-hoc 签名 | **PASS（ad-hoc 完整性，非稳定签名）** | `codesign --verify --deep --strict --verbose=2 ProxyBot.app` → `valid on disk` / `satisfies its Designated Requirement`，exit 0（`logs/codesign-verify.log`）；`codesign -dv`：`Identifier=com.proxybot.desktop`、`flags=0x2(adhoc)`、`Signature=adhoc`、`TeamIdentifier=not set`、`Sealed Resources version=2 rules=13 files=229`（上轮 227，新增 helper 与 plist） |
| 嵌套 helper 签名 | **PASS** | `codesign --verify --strict --verbose=2 …/ProxyBotHelper` → `valid on disk` + `satisfies its Designated Requirement`，exit 0；`codesign -dv`：`Identifier=ProxyBotHelper`、`Format=Mach-O thin (arm64)`、`flags=0x20002(adhoc,linker-signed)`、`Signature=adhoc`、`TeamIdentifier=not set`、`Sealed Resources=none`（`logs/codesign-dv-helper.log`） |
| Gatekeeper/公证 | **如预期拒绝** | `spctl --assess --type execute` → `rejected`（exit 3）；`xcrun stapler validate` → `does not have a ticket stapled to it`（ad-hoc dry-run，不冒充稳定签名） |
| helper `--version` / 任意参数拒绝 | **PASS** | `env -i HOME=/tmp PATH=/usr/bin:/bin "$HELPER" --version` → **exit 2**，stdout 空，stderr `ProxyBotHelper: arguments are not accepted`；`--help` 同样 exit 2（`logs/helper-version.{out,err}`、`logs/helper-help.err`） |
| helper 无参数行为 | **PASS（非 root 拒绝，不启动服务）** | `env -i HOME=/tmp PATH=/usr/bin:/bin "$HELPER"`（uid 501）→ **exit 1**，stderr `ProxyBotHelper: must be launched by launchd as root`；未注册 launchd（`/Library/LaunchDaemons/com.proxybot.desktop.helper.plist` 不存在）、未创建 `/Library/Application Support/ProxyBot/helper.sock`；`/Library/Logs/ProxyBot` 未被本轮写入（`logs/helper-noargs.{out,err}`） |
| helper 动态链接 | **记录** | `otool -L`：libobjc / Foundation / ServiceManagement / libpcap / libiconv / libSystem（无第三方 dylib） |
| helper 作为 root LaunchDaemon 实际启动、socket 协议、授权/提权 | **UNEXECUTED** | 按任务要求不注册 launchd/不实际授权；仅验证打包、签名、参数拒绝与非 root 拒绝路径 |

### 9.3 打包应用实机复验矩阵（clean env + `--realtime --inspect-socket`，40/40 PASS）

驱动：`docs/product/evidence/min95-96-round4/scripts/round4-driver.py`（输出 `logs/round4-driver.log`、`trees/round4-results.json`）；打包二进制取自新解包 `ProxyBot.app/Contents/MacOS/ProxyBot`，`env -i PATH=/usr/bin:/bin cwd=/tmp`、临时 profile/随机端口，不设置任何 `PROXYBOT_SINGBOX_*`/`PROXYBOT_GATEWAY_HOST_PROGRAM`。

| 检查 | 结果 | 证据/摘要 |
| --- | --- | --- |
| 920x720 首页目标卡无横向溢出 | **PASS** | `r4-01-home-connected-920.json` 的 `warnings=[]`（第 3 轮此处为 `goal-whole-device 32.0pt`）；`screenshots/r4-01-home-connected-920.png` |
| 920 首页入口/状态 | **PASS** | nav 6 项 + `page-home` + 三个 `goal-*` 存在；显示“已连接”“HTTP 代理…”，不含“需要修复安装/安装不完整”（内置 runtime 校验通过） |
| Cmd+1..6 导航回归 | **PASS** | Cmd+2→`devices-list`、3→`page-traffic`、4→`page-rules`、5→`page-settings`、6→`gateway-page`、1→`page-home` |
| 确认框初始焦点在弹窗内 | **PASS** | `danger-clear-button` 打开后 `focused=['confirm-cancel']`（第 3 轮为背景 `danger-clear-button`）；`trees/r4-10-confirm-open.json`、`screenshots/r4-10-confirm-open.png` |
| 确认框 Tab 不穿透背景 | **PASS** | 连续 Tab 序列严格为 `confirm-cancel → confirm-confirm → confirm-cancel → confirm-confirm → confirm-cancel → confirm-confirm → confirm-cancel`（`trees/r4-11-confirm-tab-sequence.json`；无任何背景控件） |
| 确认框 Shift+Tab 回绕 | **PASS** | Cancel 上 Shift+Tab → `focused=['confirm-confirm']` |
| Enter 在确认框真实 ClearTraffic | **PASS** | Tab 至 `confirm-confirm` → `Enter`：弹窗关闭，出现 `清除流量完成：流量已清除` toast（真实命令路径）；焦点返回 `danger-clear-button`（`screenshots/r4-12-confirm-after-enter-confirm.png`、`trees/r4-12-confirm-after-enter-confirm.json`） |
| Enter 在确认框取消 | **PASS** | 重新打开仍 autofocus `confirm-cancel`；`Enter` 关闭弹窗取消，焦点返回 `danger-clear-button`（`screenshots/r4-13-confirm-after-enter-cancel.png`、`trees/r4-13-confirm-after-enter-cancel.json`） |
| Space 仍可激活确认 | **PASS** | 重新打开 → Tab 到 `confirm-confirm` → 空格字符键：弹窗关闭 + `清除流量完成：流量已清除`（未破坏既有路径） |
| Escape 仍取消并还焦点 | **PASS** | 重新打开 → `Escape`：弹窗关闭，焦点 `danger-clear-button` |
| 向导打开/步骤 1/4 | **PASS** | `guide-button` → `wizard-modal` + `第 1/4 步`（`screenshots/r4-20-wizard-step1.png`、`trees/r4-20-wizard-step1.json`） |
| 向导 Enter 推进 step 1→2 | **PASS** | Tab 到 `wizard-primary`（7 步）→ `Enter` → `第 2/4 步`（`trees/r4-21-wizard-step2.json`、`screenshots/r4-21-wizard-step2.png`） |
| 向导 Enter 推进 step 2→3 | **PASS** | 选 `wizard-device-ios` → Tab 到 `wizard-primary`（6 步）→ `Enter` → `第 3/4 步`（`trees/r4-22-wizard-step3.json`、`screenshots/r4-22-wizard-step3.png`） |
| 向导 Enter 启动连接测试 | **PASS** | Tab 到 `wizard-test-primary` → `Enter`：生成唯一地址 `http://example.com/proxybot-test-18f6a71799929a20-00000000`（`trees/r4-23-wizard-test-running.json`、`screenshots/r4-23-wizard-test-running.png`） |
| 真实连接测试通过 | **PASS** | 经打包代理 `127.0.0.1:53405` 发送该精确 URL 的 GET → 应用捕获并显示“连接测试：已通过（观察到 1 条请求）”“测试连接通过：已捕获测试地址 1 次”（`trees/r4-24-wizard-test-passed.json`、`screenshots/r4-24-wizard-test-passed.png`） |
| 向导 Enter 推进 step 3→4 | **PASS** | Tab 到 `wizard-step-done` → `Enter` → `第 4/4 步`（`trees/r4-25-wizard-step4.json`、`screenshots/r4-25-wizard-step4.png`） |
| 向导 Enter 停止并恢复 | **PASS** | Tab 到 `wizard-stop-primary` → `Enter` → “已停止”“网络设置已恢复”，首页主按钮 `product-primary-restart`（`trees/r4-26-wizard-step4-stopped.json`、`screenshots/r4-26-wizard-step4-stopped.png`） |
| 向导 Enter 完成 | **PASS** | Tab 到 `wizard-primary`（“完成”）→ `Enter` → “接入向导已完成”、四步“已完成”（`trees/r4-27-wizard-finished.json`、`screenshots/r4-27-wizard-finished.png`）；`wizard-finish` 经 Tab+Enter 关闭弹窗 |
| 向导 Enter 关闭按钮 | **PASS** | 重新打开向导 → Tab 到 `wizard-close-button` → `Enter` → `wizard-modal` 消失 |
| 向导 Escape 仍关闭 | **PASS** | 重新打开向导 → `Escape` → `wizard-modal` 消失（保留既有行为） |
| 向导完成后首页重启 | **PASS** | `product-primary-restart` 点击后恢复“已连接”，代理端口 `53405` 重新可连接（`trees/r4-28-home-restored.json`、`screenshots/r4-28-home-restored.png`） |
| 620x720 首页目标卡无溢出 | **PASS** | `r4-30-home-620.json` 的 `warnings=[]`（第 3 轮三个目标分别 108.4/272.0/181.2pt 溢出）；`screenshots/r4-30-home-620.png`；nav+三目标均在 |
| 620 确认框焦点/陷阱/Escape | **PASS** | autofocus `confirm-cancel`；Tab → `confirm-confirm`；Escape 取消；`warnings=[]`（`trees/r4-31-narrow-confirm.json`、`screenshots/r4-31-narrow-confirm.png`） |
| 620 向导可读/无警告/Escape | **PASS** | `wizard-modal` 显示且 `warnings=[]`；Escape 关闭（`trees/r4-32-narrow-wizard.json`、`screenshots/r4-32-narrow-wizard.png`） |

驱动总计：**40 PASS / 0 FAIL / 0 WARN**（`Counter({'PASS': 40})`，`logs/round4-driver.log`、`trees/round4-results.json`）。

### 9.4 与第 3 轮对比（问题闭环）

| 第 3 轮问题（旧 run 53134189847） | 第 4 轮新 run 53139436613 实测 |
| --- | --- |
| P1 首页目标卡横向溢出（920: `goal-whole-device 32.0pt`；620: `goal-debug-web 108.4pt`、`goal-whole-device 272.0pt`、`goal-cross-network 181.2pt`） | **PASS**：920 与 620 首页 `warnings=[]`，三目标与 nav 均存在（`r4-01`、`r4-30`） |
| P2 确认弹窗初始焦点在背景、Tab 穿透 15 个背景控件才到按钮 | **PASS**：初始 `focused=['confirm-cancel']`；Tab 仅在 `confirm-cancel ↔ confirm-confirm` 循环；Shift+Tab 回绕；关闭/取消后焦点返回 `danger-clear-button` |
| P3 Enter 不激活（confirm-cancel/confirm-confirm/wizard-primary） | **PASS**：Enter 真实完成 ClearTraffic、取消确认框、推进向导 step1→2→3→4→完成、关闭向导与关闭按钮；Space/Escape 既有行为保持 |
| 新增：helper 打包/签名 | **PASS**：HelperTools/ProxyBotHelper（arm64、可执行、sha256 87847564…）与 LaunchDaemons/com.proxybot.desktop.helper.plist（717 B、Label 正确）均随包；`codesign --verify --deep --strict` 通过（ad-hoc）；helper 无参数以非 root 被拒、任意参数被拒（exit 2） |
| 内置运行时 | **PASS**：`BUNDLED_RUNTIME_VERIFY_OK: components=2 arch=arm64`；sidecar 2.3.1（新 sha 0e07b1c7…）、sing-box 1.14.4（sha 未变）；`manifestSha256=f8f6ce20…` 与文件一致 |

### 9.5 仍未执行/受限项（第 4 轮）

- 正式 Developer ID 签名/公证/stapler/Gatekeeper：**BLOCKED**（本轮仍 ad-hoc，`spctl rejected`、无 ticket；新 helper 为 linker-signed ad-hoc）。
- helper 以 root 通过 LaunchDaemon 实际启动、Unix-socket 认证协议/网关控制、SMAppService 注册/授权/卸载：**UNEXECUTED**（按任务要求未注册 launchd/未实际授权；仅验证打包、签名、参数拒绝与非 root 拒绝）。
- 真实 root + TUN/pf + sing-box 透明网关启动、WireGuard 真实握手/手机 VPN、真实手机/浏览器 CA 信任与 HTTPS 旅程、Windows 产物：同 §7 仍未执行。
- 本轮未改动任何源码/工作流，未提交 git；旧 run/旧 artifact 仍保留在 §1–§8 作为历史证据，新 run 结果不覆盖旧记录。

### 9.6 第 4 轮证据索引

`docs/product/evidence/min95-96-round4/`
- `screenshots/`（16 张）：`r4-01-home-connected-920.png`、`r4-10-confirm-open.png`、`r4-12-confirm-after-enter-confirm.png`、`r4-13-confirm-after-enter-cancel.png`、`r4-20-wizard-step1.png`～`r4-28-home-restored.png`、`r4-30-home-620.png`、`r4-31-narrow-confirm.png`、`r4-32-narrow-wizard.png`
- `trees/`（18 份）：同名 JSON + `r4-11-confirm-tab-sequence.json` + `round4-results.json`
- `logs/`：`round4-driver.log`、`round4-metadata.txt`、`checksums.log`、`runtime-verify.log`、`codesign-verify.log`、`codesign-dv-app.log`、`codesign-dv-helper.log`、`helper-version.{out,err}`、`helper-noargs.{out,err}`、`helper-help.{out,err}`、`helper-plist.txt`、`DRY-RUN-METADATA.json`、`RELEASE-STATUS.txt`
- `scripts/`：`round4-driver.py`
- 原始临时目录：`/tmp/min95-96-round4-1798808760`（可丢弃；durable 副本在上述证据目录）

## 10. 第 6 轮 W5 最终工件只读核验（run 53226852663，head cdc5731）

状态：**最终 head `cdc5731` 的 CI-only dry-run 工件已完成只读核验——身份一致、229/229 checksum OK、归档 sha256/sidecar/manifest 一致、归档成员与权限符合预期、helper/plist 哈希与 manifest 一致、runtime verify PASS、ad-hoc `codesign --verify --deep --strict` PASS、helper 非 root/参数拒绝行为 PASS。真实手机纯 HTTP 代理另由 §11 的独立监督验收通过；真实 Apple 签名/公证、真实签名 App 权限、透明网关/WireGuard、HTTPS/CA 与干净外部 Mac 仍保留各自门禁。**
验收时间：2027-01-02 09:17–09:25（Asia/Shanghai）；主机同 §1（macOS 27.3.1 Build 26C91 arm64）。仍遵守 CI-only 策略：只读 `gh run download` 到全新 `/tmp/min95-96-round6-1798852631`（与历史轮次目录独立）、未本地构建/打包、未改源码、未提交 git、未注册 launchd/未授权。

> 说明：W5 任务本身范围是**只读工件核验**（run/artifact/commit、checksum、归档与权限、哈希、runtime、ad-hoc 签名、helper 行为）。其后 Codex 独立监督验收在同一 `cdc5731` 工件上额外执行了打包应用 UI/键盘/向导和已连接小米 9 纯 HTTP 代理旅程，见 §11；§9 的旧 head `f3ecc50` 结果仍保留为历史，不用于冒充 W5 自身执行。

### 10.1 工件身份与 run/artifact/commit 一致性

| 项目 | 值 |
| --- | --- |
| run | **`53226852663`**（SUCCESS；workflow_dispatch；branch `dsh-continue-min93`；workflow `Desktop package dry-run (CI-only, no publish)`；created 2027-01-02T01:03:31Z / updated 2027-01-02T01:17:01Z；URL https://github.com/mbpz/proxybot/actions/runs/53226852663） |
| head commit（run） | `cdc5731dce89943da46f3f3fe2b8080b97a80a91`（`fix(desktop): require helper protocol v2 before start/stop/uninstall`） |
| `DRY-RUN-METADATA.json` | `commit=cdc5731dce89943da46f3f3fe2b8080b97a80a91`、`runId=53226852663`、`runUrl=…/runs/53226852663`、`repository=mbpz/proxybot`、`syntheticTag=desktop-v0.0.2-preview.9999`、`version=0.0.2`、`kind=desktop-package-dryrun-ci-only`、`published=false`、`tagCreated=false`、`signing=unsigned-not-notarized-workflow-artifact` |
| `RELEASE-STATUS.txt` | `tag=desktop-v0.0.2-preview.9999 version=0.0.2 commit=cdc5731dce89943da46f3f3fe2b8080b97a80a91 channel=preview preview=9999`；明确 UNSIGNED PREVIEW（ad-hoc integrity only）、`NOT DEVELOPER ID SIGNED/NOT NOTARIZED/NOT STAPLED/NOT GATEKEEPER-VERIFIED`、非 stable/GA |
| `release-manifest.json` | `release={tag:desktop-v0.0.2-preview.9999, version:0.0.2, preview:true, previewNumber:9999, channel:preview, commit:cdc5731dce89943da46f3f3fe2b8080b97a80a91}`；`source.commit` 同上、`source.repository=mbpz/proxybot`、`source.version=0.0.2`；`bundle.bundleId=com.proxybot.desktop`、`version=0.0.2`；`signing={adHocSigned:true, developerIdSigned:false, notarized:false, stapled:false, gatekeeper:false, status:"unsigned-preview-not-notarized", unsigned:true}` |
| artifact 1 | `desktop-package-dryrun-macos-arm64`，id **`18436904123`**，**48,523,719 bytes**，created 2027-01-02T01:16:53Z，digest `sha256:755545b7f5948d58a4a9d924fd015ed41b26e5e6db7657eb3d80394618319eb8` |
| artifact 2 | `desktop-package-dryrun-supply-chain`，id **`18436292415`**，539,164 bytes，created 2027-01-02T01:04:30Z，digest `sha256:0e0013152abf85f4d16c98188a319f4f26632f0b9b1aa2ab462b31637f524354` |
| 未使用的 cancelled/旧 run | 旧 run `53224401546`、`53225703682`、`53225813787`、`53226292509` 均被 cancelled（不作为证据）；上一轮 head `f3ecc50` / run `53139436613` 的工件**未被复用冒充**本 head |

一致性结论：run head = `DRY-RUN-METADATA.commit` = `release-manifest.release.commit` = `release-manifest.source.commit` = `cdc5731dce89943da46f3f3fe2b8080b97a80a91`；artifact 创建时间均在 run 完成前、run 为 SUCCESS；工件来自且仅来自本次 run。

### 10.2 checksum、归档 sha256 / sidecar / manifest

| 项目 | 结果 |
| --- | --- |
| `DRY-RUN-CHECKSUMS.sha256` | **PASS：229 条**；`shasum -a 256 -c` exit 0，`ok=229`，`failed=0`（`logs/checksums.log`、`logs/verify-output.log`） |
| 安装归档 | `proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz`，**46,097,007 bytes**，SHA-256 **`8ae4cce6ff326f804f5717cbdf589ec8a066747604e5f413077a43f7fb9c4c17`**；与 `.sha256` sidecar 文件、`release-manifest.json.archive.sha256` 三者一致 |
| release-manifest | `archive={bytes:46097007, name:proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz, sha256:8ae4cce6…}`；`files_count=455`（与 `tarfile` `entries_total=455` 一致） |
| runtime 清单 | 解包 `Contents/Resources/runtime/bundled-runtime.manifest.json` SHA-256 **`e268a7f80be752c22e19754dfd38856ecd6231cdadf25e77474a165c0612d30a`** = `bundle.bundledRuntime.manifestSha256` |
| 组件 `proxybot-gateway-host` | version `2.3.1`、arm64、bytes `10463072`、sha256 **`3db994b474af93380a7d673f874519b9b81eb358c370a767e50283c1eb3cd71d`**（manifest 与解包 `shasum` 一致）；clean env `proxybot --version` → `proxybot 2.3.1` |
| 组件 `sing-box` | version `1.14.4`、revision `c005f35300ce76427dc285481ec5695f5b179cd2`、tags `with_gvisor,with_quic`、arm64、bytes `41099074`、sha256 `c2ddaa009338f7900a472eadeb6189040aa65b996a5291276bea87aa2c52e634`（未变）；clean env `sing-box version` → 1.14.4 / go1.26.10 darwin/arm64 / with_gvisor,with_quic |
| `bundle.helperProgram` | `kind=bundled-privileged-helper`、path `ProxyBot.app/Contents/Library/HelperTools/ProxyBotHelper`、bytes **4,464,096**、executable=true、sha256 **`2f1e50077a39bcdb660d812347d30781f45150a1f94c4a3b4ac1287e39581ca8`**；plistPath `ProxyBot.app/Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist`、plistBytes `717`、plistSha256 **`fa7be707fb66ae086b82ef53aff18cb7e97b7d5fe7278e841c5abec0ed331d42`**；两者均在 `files` 列表中且解包实测哈希一致 |
| runtime verify | `python3 desktop/scripts/check_bundled_runtime.py verify --resources-dir <extracted>/ProxyBot.app/Contents/Resources --desktop-version 0.0.2` → **`BUNDLED_RUNTIME_VERIFY_OK: components=2 arch=arm64`**（`logs/runtime-verify.log`） |

### 10.3 归档成员与权限（tar 元数据 + 解包实测）

`tar -tzf`/`tarfile`：**entries_total=455，全部为普通文件（files=455、dirs=0、symlinks=0）**；无绝对路径、无 `..`（`bad_paths=[]`）；**无 group/world 可写文件**（`group_or_world_writable_files=[]`）；成员属主 uid=0 gid=0（tar 元数据）；4 个可执行 Mach-O 均为 `0755`，plist/Info.plist/CodeResources 为 `0644`。

| 归档成员 | tar 模式 | 大小 (bytes) | 解包实测/类型 |
| --- | --- | --- | --- |
| `ProxyBot.app/Contents/Library/HelperTools/ProxyBotHelper` | **`0755`**（`-rwxr-xr-x`） | **4,464,096** | `-rwxr-xr-x`；`Mach-O 64-bit executable arm64`；sha256 `2f1e5007…` |
| `ProxyBot.app/Contents/Library/LaunchDaemons/com.proxybot.desktop.helper.plist` | **`0644`**（`-rw-r--r--`） | **717** | `-rw-r--r--`；`plutil -p` 合法；Label `com.proxybot.desktop.helper`、BundleProgram `Contents/Library/HelperTools/ProxyBotHelper`、RunAtLoad=true、KeepAlive=true、ProcessType=Interactive、StandardOut/Err=/Library/Logs/ProxyBot/helper.log、ThrottleInterval=5；sha256 `fa7be707…` |
| `ProxyBot.app/Contents/MacOS/ProxyBot` | **`0755`**（`-rwxr-xr-x`） | **59,442,640** | `-rwxr-xr-x`；`Mach-O 64-bit executable arm64` |
| `ProxyBot.app/Contents/Resources/bin/proxybot` | **`0755`**（`-rwxr-xr-x`） | **10,463,072** | `-rwxr-xr-x`；`Mach-O 64-bit executable arm64`；sha256 `3db994b4…` |
| `ProxyBot.app/Contents/Resources/bin/sing-box` | **`0755`**（`-rwxr-xr-x`） | **41,099,074** | `-rwxr-xr-x`；`Mach-O 64-bit executable arm64`；sha256 `c2ddaa00…` |
| `ProxyBot.app/Contents/Info.plist` | `0644`（`-rw-r--r--`） | 889 | `-rw-r--r--` |
| `ProxyBot.app/Contents/_CodeSignature/CodeResources` | `0644`（`-rw-r--r--`） | 84,813 | `-rw-r--r--` |

### 10.4 ad-hoc 签名与 helper 行为（只读，不注册 launchd/不授权）

| 检查 | 结果 | 摘要 |
| --- | --- | --- |
| 整包深签 | **PASS（ad-hoc）** | `codesign --verify --deep --strict --verbose=2 ProxyBot.app` → `valid on disk` / `satisfies its Designated Requirement`，exit 0；`codesign -dv`：`Identifier=com.proxybot.desktop`、`Format=app bundle with Mach-O thin (arm64)`、`flags=0x2(adhoc)`、`Signature=adhoc`、`TeamIdentifier=not set`、`Sealed Resources version=2 rules=13 files=229`、`Total signatures=1` |
| 嵌套 helper 签名 | **PASS（ad-hoc, linker-signed）** | 单独 `codesign --verify --strict --verbose=2 …/ProxyBotHelper` → `valid on disk` + `satisfies its Designated Requirement`，exit 0；`codesign -dv`：`Identifier=ProxyBotHelper`、`Format=Mach-O thin (arm64)`、`flags=0x20002(adhoc,linker-signed)`、`Signature=adhoc`、`TeamIdentifier=not set`、`Sealed Resources=none` |
| Gatekeeper / 公证 / stapler | **如预期被拒（非稳定签名）** | `spctl --assess --type execute --verbose=4` → `rejected`（exit 3）；`xcrun stapler validate` → `does not have a ticket stapled to it` |
| helper `--version` / `--help`（任意参数） | **PASS：拒绝命令行参数** | clean env（`env -i HOME=/tmp PATH=/usr/bin:/bin`，非 root）：`ProxyBotHelper --version` → **exit 2**，stdout 空，stderr `ProxyBotHelper: arguments are not accepted`；`--help` 同样 exit 2（`logs/helper-version.{out,err}`、`logs/helper-help.err`） |
| helper 无参数、非 root | **PASS：拒绝启动** | `env -i HOME=/tmp PATH=/usr/bin:/bin ProxyBotHelper`（uid 501）→ **exit 1**，stderr `ProxyBotHelper: must be launched by launchd as root`（`logs/helper-noargs.{out,err}`）；未产生 stdout |
| 未注册 launchd / 未建 socket | **确认** | `/Library/LaunchDaemons/com.proxybot.desktop.helper.plist` 不存在；`/Library/Application Support/ProxyBot/helper.sock` 不存在（本轮未安装/注册/授权/启动任何系统服务） |

### 10.5 仍 BLOCKED / UNEXECUTED（保留，不因本轮只读核验改变）

| 项目 | 状态 | 说明 |
| --- | --- | --- |
| 真实 Apple Developer ID 签名、公证（notarytool）、stapler、Gatekeeper 通过 | **BLOCKED** | 无 Apple 凭据；本 dry-run 工件为 ad-hoc（`spctl rejected`、无 stapler ticket）；`release-manifest.signing.developerIdSigned=false/notarized=false/stapled=false/gatekeeper=false`。真实稳定发行签名流程仍是独立门禁 |
| 真实签名 App 的系统权限行为（SMAppService/Authorization Services/LaunchDaemon 注册与授权、helper 以 root 实际启动、Unix-socket 认证/协议 v2 与网关控制/卸载清理） | **BLOCKED / UNEXECUTED** | 按本轮只读核验要求未注册 launchd、未授权、未以 root 启动 helper；仅验证 helper 二进制打包/签名/参数拒绝/非 root 拒绝。真实签名 App 权限与 root helper 生命周期需签名凭据与独立验收环境 |
| 干净外部 Mac（无开发工具/无外部 sing-box/无本机残留）上的端到端用户旅程 | **UNEXECUTED** | 本轮未在外部干净机器执行；此前 §4/§9 的 clean-env headless 结果仅属于旧 head，不代表本轮 `cdc5731` |
| 真实手机/浏览器纯 HTTP 代理 | **PASS（§11）** | 小米 9 Android 11 经 Wi‑Fi 访问宿主机最终打包应用内置 HTTP 代理，curl 与系统浏览器均产生 live capture；仅覆盖明文 HTTP 代理 |
| CA 安装与信任、HTTPS 解密、真实 Wi‑Fi 透明网关（root/TUN/pf）、WireGuard 真实握手/手机 VPN | **UNEXECUTED / BLOCKED** | 仍需真实 CA 信任、root/TUN/pf、签名 helper、WireGuard peer 与系统授权 |
| 打包应用 UI 实机/键盘/向导复验（head `cdc5731`） | **PASS（§11 独立监督验收）** | 同一最终工件 40/40 PASS；W5 自身仅做只读工件核验，§9 旧 head 证据仍不冒充本 head |
| Windows 打包产物 | **未提供** | 本 workflow 仍不产出 Windows artifact（release-manifest platforms.windows.artifact=null 语义不变） |

### 10.6 第 6 轮证据索引

`docs/product/evidence/min95-96-round6/`（共 16 个文件）：
- `logs/verify-output.log`：完整只读核验输出（元数据、checksum、归档成员权限、哈希、plist、runtime verify、版本、codesign、helper 行为）
- `logs/round6-metadata.txt`：本轮 run/artifact/digest/commit/哈希/权限/结果摘要
- `logs/checksums.log`（229 OK）、`logs/runtime-verify.log`（BUNDLED_RUNTIME_VERIFY_OK）
- `logs/codesign-verify.log`、`logs/codesign-dv-app.log`、`logs/codesign-dv-helper.log`
- `logs/helper-version.{out,err}`、`logs/helper-help.{out,err}`、`logs/helper-noargs.{out,err}`
- `logs/DRY-RUN-METADATA.json`、`logs/RELEASE-STATUS.txt`
- `scripts/round6-verify.sh`：本轮只读核验脚本（不含下载/构建步骤；下载命令为 `gh run download 53226852663 -n desktop-package-dryrun-macos-arm64 -D <dir>/app` 与 `-n desktop-package-dryrun-supply-chain -D <dir>/sc`）
- 原始临时目录：`/tmp/min95-96-round6-1798852631`（可丢弃；durable 副本在上述证据目录）。旧轮证据 `docs/product/evidence/min95-96/`（round 3）与 `docs/product/evidence/min95-96-round4/`（round 4）保留为历史，不用于本轮身份。

## 11. Codex 独立监督验收：最终工件 UI 与小米 9 HTTP 代理

验收对象仍是 W5 的最终 CI 工件（run `53226852663`、主 artifact `18436904123`、代码 head `cdc5731`）；未在本地构建或打包 release。

### 11.1 最终打包应用 40/40

只读下载并解包 CI artifact，在隔离临时 `HOME`/profile、随机本地端口和 clean env 中启动打包后的 `ProxyBot.app`，运行 `docs/product/evidence/min95-96-round4/scripts/round4-driver.py`：**40 PASS / 0 FAIL**。

覆盖 920x720/620x720 首页无 overflow、任务导航与高级诊断、Cmd+1..6、确认框 autofocus/Tab trap/Shift+Tab/Enter/Space/Escape、四步向导键盘完成、唯一测试 URL 的打包 HTTP listener 真实捕获、真实停止/恢复、重启恢复 listener 与最终响应性。证据：`docs/product/evidence/min95-96-round6-supervisor/round4-results.json` 及三张代表截图。

### 11.2 已连接小米 9 的纯 HTTP 代理旅程

* 设备：Xiaomi MI 9，Android 11，ADB serial `f1a524f0`；设备能经 Wi‑Fi ping 宿主机 `192.168.3.207`。
* 同一最终打包应用以 bundled backend 启动 LAN HTTP listener `192.168.3.207:61936`，手机设置真实全局代理到该端点。
* 手机 curl 经代理得到预期 HTTP 404 测试响应；再用 Android 系统浏览器打开唯一路径，打包应用捕获递增：`traffic_total 2 → 3`、`traffic_live_inserted 2 → 3`、`last_event=traffic live: +1 inserted, 0 pending`、无 bridge/backend error。
* 验收后手机代理恢复为 `:0`，临时打包应用终止。状态与运行元数据见 `docs/product/evidence/min95-96-round6-supervisor/{xiaomi9-http-status.json,run-metadata.json}`。

结论：最终 CI 打包工件的 UI/键盘/窄窗/主流程，以及真实手机到宿主机内置 HTTP 代理的明文 HTTP 捕获已经执行通过。MIN-95 可据此置 Done；透明网关/WireGuard/HTTPS-CA、稳定签名与干净外部 Mac 不被本条结论覆盖。
