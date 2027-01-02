# Desktop Productization 验收报告（MIN-100 / 产品化-07）

状态：**CI-only 未签名 arm64 打包 PASS，且未签名/ad-hoc 包由产品负责人明确接受为 Mac Desktop 可交付件；Developer ID 签名、公证与 Gatekeeper 不再是完成门禁。真实 root/TUN/手机功能验收仍单独记录。**
报告更新：2027-01-02（第 6 轮，MIN-97 T1/T2/T3 与 MIN-99 helper 重对账内部 P0 收敛）
范围：MIN-94..99 收口验收。原则：只用 **GitHub Actions 产出的工件** 做验收；本地只做源码、调试测试、格式检查和已有工件的只读核对。未执行项明确写 `BLOCKED`/`UNEXECUTED`。

## 0. 产品负责人交付口径（2027-01-02，覆盖历史稳定签名门禁）

产品负责人明确：**Mac Desktop 不需要 Apple Developer ID 签名、公证或 Gatekeeper，CI 打出未签名包即可作为交付物。** 因而：

* CI 产出的 ad-hoc/未签名 `ProxyBot.app`、安装归档、checksum、runtime manifest 与 supply-chain 工件是正式可交付包；不需要等待 Apple secrets 或 cleared license sign-off 才能完成打包类工作。
* 下文的 Developer ID/notarization/stable signing 只描述可选的未来发布加固，不再是 MIN-96/MIN-100 的完成阻断项。
* 未签名事实必须继续如实记录，不能把 ad-hoc 包写成 Developer ID/notarized；但它不再影响包是否可交付。
* 特权 helper 当前仍要求 Developer ID peer；这是未签名包下的产品功能缺口，需按实现问题跟踪，不能再用“缺少签名凭据”解释。真实 root/TUN/launchd、设备和网络验收仍按各自 issue 记录。
* 对本次 Desktop 交付，关闭门禁是 **main 上 CI 成功产出的未签名 arm64 包及其 checksums/manifest**；真实 root/TUN/SMAppService、外部干净 Mac 与手机矩阵作为后续增强验证记录，不再阻塞本次打包交付收口。

## 1. 本轮完成情况（P0 闭环）

> 本节保留前两轮已下载并核验的具体 run/commit/hash 作为历史 P0 证据。代码每前进一次都会由同一 dry-run workflow 重建；最终 head 对应的 CI run 与工件的身份以 Draft PR #122 的 checks、run metadata 和 Linear 复核评论为准，不用旧 run 冒充新提交的工件。

### 1.1 分支整合与 PR

- 隔离工作树：`/Users/doug/ai/system/proxybot/.agents/worktrees/dsh-15c80e2e-a041`，分支 `dsh-15c80e2e-a041`。
- 已整合 `origin/main` 的 `2123568`（PR #120 onboarding 简化），并在 main 前进到 `8b198bf`（PR #121 / 2.3.1 Preview 3 发布线）后再次合并以保持无冲突；合并提交 `4f5f9dd`、`f770b7d`。
- 冲突解决（`desktop/src/components.rs`、`guide.rs`、`tests.rs`）：保留本轮产品化向导结构（四条步骤、目标自动选模式、禁用工程术语），其简化 onboarding 目标取代旧长指南；保留 PR #120 的 Lite Web 简化与文档改动；`desktop-preview-release.yml` 保留 main 的“只发布安装归档”语义，同时保留 GPL-3.0 材料说明并修正源材料可获取性措辞。
- Draft PR **#122**：https://github.com/mbpz/proxybot/pull/122 ，基于 `main`；本轮结束前状态 **`MERGEABLE` / `CLEAN`**（所有现有检查通过）。未合并、未打 tag、未创建/修改 Release。

### 1.2 CI-only Desktop 打包 dry-run（真实执行）

- 新增 `.github/workflows/desktop-package-dryrun.yml`：仅 `workflow_dispatch` 或带 `package-dryrun` label 的 PR 触发；`permissions: contents: read`；无 `contents: write`、无 publish/tag/Release 步骤、无 secrets；`retention-days: 7`。
- 实际执行：**run `53125513831` — SUCCESS**，commit `e8ca18f6887a81f6887c9d8e944d021dee5496f3`，event `pull_request`：
  - run URL: https://github.com/mbpz/proxybot/actions/runs/53125513831
  - artifact 1: `desktop-package-dryrun-macos-arm64`（id `18396212528`，46,332,954 bytes，expires 2027-01-08）
  - artifact 2: `desktop-package-dryrun-supply-chain`（id `18396725445`，539,164 bytes，expires 2027-01-08）
  - synthetic identity 仅传给 packager：`desktop-v0.0.2-preview.9999`；已确认远端不存在该 tag（`git ls-remote --tags` 计数 0），`DRY-RUN-METADATA.json` 记录 `published=false`、`tagCreated=false`。
- 该 run 前两次真实失败与修复（均已提交并有 contract 断言）：
  1. `53118360557`：gateway host sidecar 是 Lite CLI，`proxybot --version` 报 `2.3.1`，而 pin 以 desktop 版本 `0.0.2` 预期。修复：pin 改为 `versionSource=minimal-package` + 显式 `version=2.3.1`，生成/校验与 `minimal/Cargo.toml` 保持一致，不一致时 pin 校验失败。
  2. `53120622686`：packager 拒绝 `preview.0`（`TAG_RE` 要求 `preview.N` 且 N≥1）。修复：合法但故意未发布的 `preview.9999`，并增加 contract 断言该 synthetic identity 通过 packager 的 `parse_tag`/`validate_identity`，且 workflow 无发布/tag/Release/secrets 动作。
  3. 另在只读工件核对中发现 `DRY-RUN-CHECKSUMS.sha256` 把未作为顶层上传的中间目录 `ProxyBot.app/` 纳入（230 个不可读条目）。修复：checksums 仅覆盖实际上传文件，contract 断言禁止回归；`53125513831` 的 229 条 checksum 全部 `OK`。

### 1.3 只读工件核验（run 53125513831）

下载命令（只读，不本地构建/打包）：

```bash
rm -rf /tmp/dsh-dryrun-53125513831
mkdir -p /tmp/dsh-dryrun-53125513831
gh run download 53125513831 --dir /tmp/dsh-dryrun-53125513831
cd /tmp/dsh-dryrun-53125513831/desktop-package-dryrun-macos-arm64
shasum -a 256 -c DRY-RUN-CHECKSUMS.sha256     # 229 entries, all OK, 0 FAILED
shasum -a 256 -c proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz.sha256
```

核验结果：

| 项目 | 结果 |
| --- | --- |
| `DRY-RUN-CHECKSUMS.sha256`（229 条，仅上传文件） | **PASS**（`shasum -a 256 -c` exit 0，0 FAILED） |
| 安装归档 `proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz` | **PASS**，SHA-256 `7a095c8bd4a6bb3c79798f9849ee94b642c27fb7428f7d36cf3f012c1fb8cd9b`（与 `.sha256` sidecar 一致） |
| `release-manifest.json` | **PASS**，SHA-256 `677d5d5568ea1928ea70487a0efe2813b762936aff75ac0bc6259f406aa957e4`；release.tag=`desktop-v0.0.2-preview.9999`、version `0.0.2`、channel `preview`、commit `e8ca18f…`；bundle `com.proxybot.desktop` / `0.0.2` |
| 归档结构 | **PASS**：453 entries，无绝对路径/`..`；含 `ProxyBot.app/Contents/{Info.plist,MacOS/ProxyBot,Resources/bin/proxybot,Resources/bin/sing-box,Resources/runtime/bundled-runtime.manifest.json,Resources/licenses/SING-BOX-*,Resources/_CodeSignature/CodeResources}` |
| 运行时清单 `bundle.bundledRuntime.manifestSha256` | **PASS**：`2c1cdd21823b3840b76a7ec4b94eb42a15e09c50e5d1378c8ba06daae8399b39` 与解包文件一致 |
| 组件 `proxybot-gateway-host` | **PASS**：version `2.3.1`、arch `arm64`、bytes `10463056`、sha256 `83eb28df380230e8c24f0655ff85309986ef9c71c6af57e379583dc414557fd2`，MIT；`proxybot --version` 输出 `proxybot 2.3.1` |
| 组件 `sing-box` | **PASS**：version `1.14.4`、revision `c005f35300ce76427dc285481ec5695f5b179cd2`、tags `with_gvisor,with_quic`、Go `go1.26.10 darwin/arm64`、arch `arm64`、bytes `41099074`、sha256 `c2ddaa009338f7900a472eadeb6189040aa65b996a5291276bea87aa2c52e634`，GPL-3.0-only；`sing-box version` 输出与清单一致 |
| 运行时验收命令 | `python3 desktop/scripts/check_bundled_runtime.py verify --resources-dir <extracted>/ProxyBot.app/Contents/Resources --desktop-version 0.0.2` → `BUNDLED_RUNTIME_VERIFY_OK: components=2 arch=arm64` |
| GPL-3.0 许可证/第三方声明/源提供材料 | **PASS**（随包存在）：`licenses/SING-BOX-GPL-3.0.txt`、`SING-BOX-NOTICES.md`、`SING-BOX-SOURCE-OFFER.md`、`LICENSE`、`THIRD_PARTY_*`、`THIRD_PARTY_SBOM.cdx.json`；`licenses/texts/**` 均在归档中 |
| 对应源码归档 `sing-box-1.14.4-source.tar.gz` | **PASS**：1,985,105 bytes，SHA-256 `758ebad0224d5fa38c03caf450ebf8da389a3b8b36dcf6418ca28e48bcf6ed9d`，与 release-manifest `bundle.bundledRuntime.sourceArchive` 一致；1769 entries，全部以 `sing-box-1.14.4/` 前缀、含 `LICENSE` 与 `cmd/sing-box/main.go` |
| 签名状态（仅记录，不冒充正式签名） | ad-hoc bundle signature：`codesign --verify --deep --strict` → valid on disk / satisfies Designated Requirement；`Identifier=com.proxybot.desktop`、`Signature=adhoc`、`TeamIdentifier=not set`；`developerIdSigned=false`、`notarized=false`、`gatekeeper=false` |
| 上传工件有效期 | 7 天后（2027-01-08）自动过期；本次只读核验在 `/tmp/dsh-dryrun-53125513831` 进行，未提交任何二进制/工件到仓库 |

### 1.4 稳定签名链 fake-tools 功能回归与 helper 打包集成（第 4 轮新增）

本轮不依赖真实 Apple 凭据，但把此前只做静态 workflow 断言的稳定签名链提升为真实执行的 CI-only fake-tools 功能回归。新回归实际执行 `sign → 上传 artifact → 新 job 下载 → verify`，并修复了回归暴露出的真实流水线缺陷：

1. `sign_command` 引用未定义的 `resources`（真实 tag 运行会 NameError）。
2. 候选 bundle 未复制 runtime pin 要求的 sing-box GPL/notices/source-offer 材料，pre-sign runtime 校验必然失败。
3. 嵌套二进制 codesign 会改变字节，但 runtime manifest 仍记录签名前哈希；现在签完 `proxybot` / `sing-box` / `ProxyBotHelper` 后重建并复验 runtime manifest，再签 App。
4. 确定性归档只给主可执行文件 0755，内嵌 sidecar/sing-box 会丢可执行位；现在三个嵌套可执行文件都保留 0755。
5. verify 现在校验 receipt 中三项嵌套签名记录（proxybot、sing-box、ProxyBotHelper）及哈希，并新增 helper/plist runtime 材料与归档绑定校验。

CI 接线（`.github/workflows/desktop-release-contract.yml`）：

- `stable-sign-fake-tools-sign`（Ubuntu）：合成 Mach-O、test-only cleared inventory、fake Apple 工具，真实执行 sign 并上传 `desktop-stable-sign-fake-artifact`。
- `stable-sign-fake-tools-download-verify`（独立 job）：下载 artifact 后重新 verify，并对下载副本执行 9 项篡改/缺失 fail-closed（归档、receipt、manifest、嵌套二进制、GPL、对应源码、嵌套签名记录、helper 二进制、helper plist）。
- `stable-sign-fake-tools-negative-regression`（macOS）：运行旧版 47 项负向/回执套件（真实系统工具路径断言需要 macOS）。
- `desktop-host-service-lifecycle-unit`（macOS）：执行 host-service 升级/拒绝回滚/退出/崩溃恢复/幂等停止/卸载数据保留单测。

本地实际执行（本轮）：

```bash
python3 .github/scripts/desktop_stable_sign_functional_test.py --phase sign --artifact-dir <tmp>/artifact
# DESKTOP_STABLE_FUNCTIONAL_SIGN_OK nested_order=proxybot,sing-box,ProxyBotHelper,app
python3 .github/scripts/desktop_stable_sign_functional_test.py --phase verify-downloaded --artifact-dir <tmp>/artifact
# DESKTOP_STABLE_FUNCTIONAL_VERIFY_OK downloaded=true tamper_cases=9 ...
python3 .github/scripts/desktop_stable_sign_test.py --json-out <tmp>/legacy.json
# cases=47 allPassed=true
bash .github/scripts/test-desktop-release-contract.sh
# DESKTOP-RELEASE-CONTRACT RESULT: PASS=39
```

真实 CI 运行 `53138069619`（head `78c93dd`）上述 contract / 两阶段 sign→download→verify / 47 项负向套件 / host-service 生命周期 job **全部 SUCCESS**；最终 head `f3ecc50` 的 contract run `53139422002` 同样 **全部 SUCCESS**。新代码的 CI-only dry-run 工件 run `53139436613` **SUCCESS**（artifact `desktop-package-dryrun-macos-arm64` id `18402162874`），第 4 轮打包 App 复验 **40/40 PASS**：920/620 首页目标卡无溢出、确认弹窗焦点陷阱/Tab/Enter、向导 Enter/Escape、helper 与 plist 随包且 ad-hoc `codesign --deep` 通过；详见 `docs/product/ci-artifact-verification.md` §9 与 `docs/product/evidence/min95-96-round4/`。该轮只证明 fake-tools/打包/源码/单测；真实 Developer ID、notarization、cleared license inventory 与真实系统权限仍未执行，正式稳定发布继续 BLOCKED。

## 2. 源码树自动化验证（本轮复跑/相关）

| 命令 | 结果 |
| --- | --- |
| `cargo test --locked --manifest-path desktop/Cargo.toml` | **92 helper + 205 main + 8 harness = 305 passed, 0 failed**（第 6 轮当前工作树；含 MIN-97 T1/T2/T3、MIN-99 helper snapshot、MIN-95 UI 回归） |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib gateway::helper_service` | **19 passed** |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib gateway::device_snapshot` | **2 passed** |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib device_registry` | **4 passed** |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib 'gateway::run::tests::'` | **53 passed**（真实 `/opt/homebrew/bin/sing-box` 1.14.4 `check` 通过 block_quic+devices 配置；fake 进程边界证明 check 失败不 spawn run/不回退） |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib 'gateway::transport::tests::'` | **15 passed** |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --test runtime_contract` | **3 passed**（真实并发 HTTP body + WebSocket payload metadata-only 不持久化） |
| `cargo test --locked --manifest-path desktop/Cargo.toml rules_presets::` / `gateway_host_resolution_tests` | **12 passed / 10 passed**（真实 Engine/DeviceRegistry 撤销、删除、改址、All 清理旧 devices 文件与启动 fail-closed） |
| `cargo fmt --manifest-path desktop/Cargo.toml --check && cargo fmt --manifest-path crates/Cargo.toml --check` | **PASS** |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib rules::tests` | **4 passed** |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib metadata_only_rule_switch` | **1 passed**（真实捕获运行时：仅元数据不保存请求/响应体、转发不变） |
| `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib installed_service_policy` | **1 passed** |
| `cargo fmt --check`（desktop + engine） | **PASS** |
| `bash .github/scripts/test-desktop-release-contract.sh` | **PASS=38**（fixture-only contract test：synthetic dry-run identity、workflow 无发布/tag/Release/secrets、缺件/篡改/许可证/源码包/checksum 范围断言；**不是**真实 release 工件） |
| `python3 desktop/scripts/check_bundled_runtime.py pin` | `BUNDLED_RUNTIME_PIN_OK: sing-box=1.14.4 revision=c005f353… tags=with_gvisor,with_quic arch=arm64 components=2`（sidecar pin 2.3.1 与 minimal 一致） |
| 本地 release 构建/打包 | **未执行**（遵守 GitHub Actions only 策略） |

> 说明：engine 全量测试中仍有 2 个既有环境依赖失败（`gateway::wireguard_daemon::tests::{stop_does_not_signal_a_reused_or_foreign_pid, profile_stop_and_status_are_confined_and_never_signal_other_profiles}`，需要本机 pid/ps 权限）；与本次改动文件无关（未修改 wireguard_daemon）。CLI/Lite Windows 边界不在本次 Desktop 验收范围。

## 3. 三条用户旅程验收矩阵（真实产品验收仍未完成）

| 旅程 | 自动化/模型证据 | 干净 macOS + 真实设备/最终稳定工件 | 结论 |
| --- | --- | --- | --- |
| A. 调试网页/App 请求（HTTP 代理） | headless：首页目标选择→自动选 HTTP 代理→四步向导→测试连接（每轮生成唯一 `http://example.com/proxybot-test-*` 地址，只在捕获到相同 host/path 时通过；350ms 重试、15s 超时；无关后台流量不得通过）→停止并恢复（真实 Disconnect 后才显示已停止） | 已核验 CI dry-run 工件包含应用/运行时并可启动校验；但**未在干净 macOS 上按用户旅程手动执行**（安装、信任 CA、浏览器/API 走代理、捕获、恢复） | 自动化 PASS；真实旅程 **UNEXECUTED/BLOCKED** |
| B. 不读取代理的 App/整台设备（局域网透明网关） | 向导授权/运行时门禁模型 PASS；规则预设拒绝/生效矩阵 PASS；真实 Engine registry 设备撤销/改址/All 清理与启动 fail-closed 测试通过；host_service/helper 认证 IPC、SMAppService 桥接与生命周期单测通过 | 旧 dry-run 工件含 pinned sing-box 与 gateway sidecar；新 helper 已进入打包/签名代码，**未在真实 Mac 上以 root/TUN/pf + 真实手机验收**；真实系统授权 **UNEXECUTED/BLOCKED** | 自动化 PASS；真实旅程 **BLOCKED** |
| C. 跨网络接入（WireGuard） | 向导客户端要求/握手未知不显示成功 PASS；helper 协议 18 passed | 工件含 gateway sidecar (WireGuard daemon)；**未用真实手机导入配置/握手/捕获验收** | 自动化 PASS；真机 **BLOCKED** |

## 4. 生命周期、升级/回滚、恢复与卸载

| 项目 | 证据 | 结论 |
| --- | --- | --- |
| 首次授权（系统弹窗，无终端/sudo） | `RealHostSystem` 已通过 ObjC runtime 接 SMAppService `registerAndReturnError`/`status`/`unregisterAndReturnError`；helper 连接先经 OS 代码签名校验（Developer ID + Team ID + `com.proxybot.desktop` bundle id）再加载每用户 0600 pairing key；未授权 UID 自建 key+合法 HMAC 在 runtime/backend 前被拒绝；FakeHost 状态机与 helper server 回环通过 | 源码/自动化 PASS；真实签名 App 系统弹窗/真实 SecCode 接受路径 **UNEXECUTED/BLOCKED** |
| 睡眠/唤醒、Wi‑Fi/有线切换、LAN IP 变化收敛 | `macos_events.rs` 生产监听 NSWorkspace wake、SCDynamicStore 网络路径/IP 快照 diff、helper IPC/SMAppService 独立存在性观察；400ms 去抖/合并 + single-flight，事件映射到 `apply_host_service_event` → fail-closed executor；fake source/adapter 测试通过，真实系统回调未执行 | 自动化 PASS；真实 Mac 事件端到端 **UNEXECUTED** |
| helper 崩溃/应用崩溃恢复 | plist `RunAtLoad/KeepAlive` + `HelperPresenceMonitor` 独立边沿检测 helper crash/重注册（不依赖 GatewayStatus）；崩溃/非干净退出恢复测试通过；真实权限清理未执行 | 自动化 PASS；真实 **UNEXECUTED** |
| 旧版本 helper 升级/版本不匹配拒绝 | SMAppService 升级不先 unregister；升级被拒绝/验证失败保留旧注册并用例通过；helper 协议版本/helper/runtime 版本匹配 18 passed | 自动化 PASS；真实升级/回滚 **UNEXECUTED** |
| 卸载保留/删除数据 | 先验证 SMAppService 注册/清理 residual 再执行数据策略；KeepData 默认保留、DeleteData 连同 helper.key 清理；失败不删数据用例通过 | 自动化 PASS；真实卸载 **UNEXECUTED/BLOCKED** |
| 停止幂等与恢复失败真实上报 | 状态机 + 残差报告测试通过；失败不显示成功 | PASS（自动化） |

## 5. 仍需外部门禁 / Codex 复核步骤

1. **签名/公证**：本 dry-run 工件为 ad-hoc 签名 workflow artifact，**不是** Developer ID 签名/公证/stapler/Gatekeeper 验证的稳定产品。`desktop-stable-release.yml` 已补齐完整 App、Lite sidecar、pinned sing-box、runtime manifest、对应源码和许可证的构建输入，并逐层签嵌套组件；下载的稳定工件会在独立 `publish-stable` job 中重新验签，只有通过才发布。真实 Apple Developer ID/notarization 凭据和 cleared license inventory 仍缺失，所以正式签名执行和发布结论继续 **BLOCKED/UNEXECUTED**。
2. **GPL-3.0 法律确认**：许可证文本、第三方声明、对应源码归档与源提供说明已随 dry-run 工件生成并核验；当前 Preview 发布 workflow 按 main 要求只挂安装归档，对应源码保留在 CI 工件/源提供说明中。合格法律审查仍 **BLOCKED**，需产品经理/监督者确认。
3. **真实产品验收**：由 Codex 在干净 macOS（不安装 sing-box/WireGuard/开发工具）用 CI 工件执行三条旅程、升级/回滚、退出/崩溃恢复、卸载残留检查；与真实手机（Wi‑Fi 透明网关/证书信任）验收分开记录。
4. **P1 状态**：可识别连接测试、网关设备选择器、真实 helper 可执行文件/认证 IPC/SMAppService 桥接/App 按钮接线，以及 helper 随 CI dry-run/preview/stable 打包签名的代码已实现并有自动化回归；仍待真实签名 App 上的系统授权/launchd/root 清理、真实网关规则 root/TUN 效果、新 dry-run 工件的打包 App 复验，以及干净 Mac/真机验收。
5. 当前未合并、未创建/修改 Preview 或稳定版 tag/Release；由 Codex 审核 PR #122 后决定合并与发布。

## 6. 已知限制与风险

- 本地开发树（非打包）没有 `Resources/runtime-manifest.json` 与内置组件，因此 `runtime_ready=false`，首页显示“需要修复安装”是诚实结果；正式验收必须用 CI 打包工件。
- `RealHostSystem` 的 SMAppService 桥接与 `ProxyBotHelper` 认证 IPC 已实现并接入 App 按钮；但真实系统授权/launchd 加载/root 清理需要已签名 App bundle 和真实管理员交互，当前本地与 fake-tools 测试不能冒充；`ProxyBotHelper` 已随三条 CI 打包/签名流水线进入 `Contents/Library/HelperTools/`，plist 进入 `Contents/Library/LaunchDaemons/`。
- **第 6 轮信任锚与边界（含监督中间复核补丁）**：root helper 仅接受与本 helper 同一 Apple Developer ID Team 且 identifier 为 `com.proxybot.desktop` 的已签名 App 进程（Security.framework SecCode 校验，ad-hoc/linker-signed/未签名/错 Team/错 bundle 全部 fail-closed）；随后要求 KERNEL peer UID 等于当前 Console 用户（`SCDynamicStoreCopyConsoleUser`，Create 规则对象用 RAII `CfOwned`/`CFRelease` 释放），并把该 UID 写入 root-owned 0700 状态目录的 0600 `authorized-uid` 绑定文件；之后仅该已授权 UID 可通过。未授权/第二 UID 即使运行同签名 App、在其 profile 创建 0600 key 并发送合法 HMAC，也在加载 key/runtime/构造 backend 之前被拒绝。key 以 `O_NOFOLLOW` 同一 fd 读取并 fstat 校验 regular/owner/0600/32 字节/非全零，错误/日志/IPC 不含 key。真实 Developer ID 签名 App 的 SecCode 接受路径与真实 root launchd 授权仍 **UNEXECUTED/BLOCKED**。
- **第 6 轮设备快照信任链（含监督中间复核补丁）**：App 在调用 helper 启动前从只读 SQLite 读取实时 registry，写入带 generation/content SHA-256/HMAC 的 `rules/device-snapshot.json`；helper 以 owner/0600/非 symlink 同一 fd 读取并验证签名、与持久 registry 只读重读内容比对（旧快照→Stale）、root-owned generation 防重放；`RulesPresets::render_gateway_devices_for_records` 进行纯内存验证/规范化，**helper 不再以 root 写/删用户 home 任何路径**，只把已校验 devices JSON 写入自身 root-owned 0700 状态目录的 `gateway-devices-<uid>.json`（0600）并把该不可变路径交给 supervisor。`helper_snapshot` 测试覆盖用户 `rules` 祖先目录在校验后被替换为 symlink、helper 只写 root state、用户 devices 路径替换不影响 supervisor 加载；真实 root/TUN 下启动与手机流量仍 **UNEXECUTED**。
- **第 6 轮 root state 生命周期（监督补丁）**：卸载时由 App 在 SMAppService unregister **之前**调用已绑定 UID 的 authenticated helper `UninstallService`，`RealHelperBackend::authorize_uninstall` 清理 root-owned `authorized-uid`、`device-snapshot-<uid>.generation`、`gateway-devices-<uid>.json`；Enabled helper 不可达时 fail-closed（不 unregister），`RequiresApproval` 的 daemon 从未运行且无 root state，直接允许 unregister 不被卡死；删除权限绑定**不删除**用户保留数据（KeepData 仍保留历史/CA/配置，DeleteData 仍走既有数据策略）。清理后重装可为新的 Console UID 重新绑定，不再单用户锁死。测试：`helper_backend_authorize_uninstall_clears_root_binding_and_allows_reinstall_for_new_uid`、`requires_approval_unregister_skips_helper_state_cleanup_and_succeeds`、`enabled_unregister_fails_closed_when_helper_state_cleanup_is_unreachable`、`enabled_unregister_cleans_root_state_before_daemon_unregister`；真实签名 App 卸载/重装 **UNEXECUTED**。
- **第 6 轮 helper 协议滚动兼容**：`HELPER_PROTOCOL_VERSION` 提升为 `2`（新增 helper 实例身份、能力与卸载 root-state 清理）；`HelperServiceStatus.helper_instance_id` 为 `Option<String>` 且 `None` 时 `skip_serializing_if` 省略，旧协议-1 helper 的 4 字段 status 签名仍用旧 canonical 格式验证，新 helper 携带实例身份时用 5 字段 canonical；新客户端先验签成功后再读版本/状态，旧协议/无 capability 响应虽可认证但必须映射为 `helper_protocol_mismatch`/NeedsUpgrade，只允许受控升级路径，不进入 start/stop/uninstall；同 semantic version 但旧协议号也判 NeedsUpgrade，不信任未验签版本字段。测试：`legacy_four_field_status_fixture_verifies_and_version_is_not_trusted_before_auth`、`new_client_authenticates_legacy_four_field_helper_and_reports_upgrade_not_protocol_damage`、`same_semantic_version_old_protocol_helper_is_needs_upgrade_not_compatible`。
- 设备归属范围可由规则页的设备选择器设置；保存时从真实注册设备生成 `--devices` 文件，没有有效 IPv4 地址的设备不会被列出。范围只决定归属，不是拦截名单，开始或重启局域网网关后生效。
- `block_quic`/设备范围修改在下次开始网关时生效；`content_mode`（仅元数据）等待正在进行的捕获读锁释放后应用到后续请求，不再因 `try_write` 竞争而静默保留旧策略。历史已保存内容不自动删除。
- 透明网关/WireGuard 的 L3/L4 流证据固定仅元数据；HTTP/HTTPS 请求/响应体是否保存由“仅元数据”开关控制，HTTPS 明文仍依赖用户信任证书且无证书固定。
- `sing-box` 版本固定 1.14.4 / revision `c005f353…`；gateway sidecar 版本随 `minimal/Cargo.toml`（当前 2.3.1）并在 pin 中显式记录，`validate_pin` 会在漂移时失败。
- dry-run 工件保留 7 天（workflow artifact），过期后需重新触发 CI；未在仓库提交任何生成二进制/工件/临时文件。

## 7. 第 6 轮内部 P0 修复（MIN-97 T1/T2/T3 + MIN-99）

### 7.1 T1 授权边界

- 改动：`desktop/src/helper_server.rs`（`PeerCredentials`、`PeerAuthorizer`、`SystemPeerAuthorizer`、SecCode/CF FFI、服务端授权在 key/runtime/backend 之前）、`desktop/src/host_service.rs`（key 以 `O_NOFOLLOW|O_CLOEXEC|O_NONBLOCK` 同一 fd 读取并 fstat 校验 regular/owner/0600/32 字节/非全零 secret；每次新连接重新加载并拒绝已变化 key）。
- 测试：`unauthorized_uid_with_own_0600_key_and_valid_hmac_is_rejected_before_runtime_or_backend`、`console_uid_binding_rejects_second_uid_even_when_signature_authorizer_allows_both`、`console_user_cf_wrapper_releases_owned_objects_and_is_null_safe`、`real_socket_reports_kernel_peer_uid_and_pid_to_authorizer`、`code_signature_authorization_rejects_adhoc_unsigned_and_mismatched_identities`、`system_authorizer_fails_closed_for_unsigned_or_adhoc_test_process`、`pairing_key_change_after_session_is_rejected`、`helper_pairing_key_loader_fails_closed_on_symlink_permissions_owner_size_and_content`、`helper_pairing_key_is_validated_and_read_from_the_same_open_descriptor`、`helper_pairing_key_errors_never_contain_key_material`。
- 已执行：fake authorizer 下授权 UID 成功、未授权 UID 自建 0600 key + 合法 HMAC 在 loader/backend 前被拒绝（loader_calls=0/backend_calls=0）；真实 Security FFI 在未签名/ad-hoc 测试进程上 fail-closed。真实 Developer ID 签名 App 的 SecCode 接受路径 **UNEXECUTED**。

### 7.2 T2 有界并发与慢连接隔离

- 改动（监督补丁后）：nonblocking accept + **事件驱动读阶段**，半包慢连接只占受限 `pending` 槽（不占 worker/每 UID runtime 锁）；完整请求（newline/EOF）直接进有界处理队列，由固定 worker 池（默认 4）+有界队列（默认 16）处理；每连接 5s deadline/2s 超时，pending 上限取 `queue_capacity`，超限慢连接快速关闭；已授权快速请求保留公平路径不被慢连接饿死；每 UID `HelperSession { secret, runtime: Mutex<HelperRuntime> }` 串行化并发 start/stop；`HelperBackend: Send`。
- 测试：`slow_half_request_does_not_block_authorized_status`（真实 Unix socket 半包占位期间 status <1s 完成）、`saturated_slow_connections_are_bounded_and_authorized_status_is_served`、`four_slow_connections_never_occupy_the_authorized_processing_workers`、`concurrent_start_and_stop_are_serialized_and_idempotent`（8 并发 start 1 Started+7 AlreadyRunning、stop 1 Stopped+7 AlreadyStopped、max_active_backend_calls=1）。
- 已执行：上述真实 socket 与并发回归通过；真实 root 多连接压测 **UNEXECUTED**。

### 7.3 MIN-99 helper 实时设备重对账

- 共用流程：`RulesPresets::render_gateway_devices_for_records` 为 direct/helper 共用纯内存验证/规范化；非特权 App 用 `reconcile_singbox_start_inputs` 写/校验自身 profile，helper 只写 root-owned 状态目录并把不可变路径交给 supervisor；旧的 helper-only `gateway_start_options_from_profile` 仅校验 devices 文件的调用点已移除，helper 不再对用户 home 执行任何 create/rename/remove。
- 新增 `crates/proxybot-engine/src/gateway/device_snapshot.rs`（canonical device records、generation、content SHA-256、HMAC-SHA256、签名/验签/stale 比对、owner/0600/O_NOFOLLOW 安全读写、原子写）与 `DeviceRegistry::list_devices_read_only`；`desktop/src/helper_snapshot.rs` 负责 helper 端实时 DB 重读、root-owned generation 防重放、symlink/owner/mode/目录检查与 stale file 清理。
- 测试：`gateway::device_snapshot::tests::snapshot_signs_verifies_and_binds_content_hash_and_generation`、`snapshot_secure_read_rejects_symlink_broad_mode_and_wrong_owner`、`helper_snapshot::tests::helper_guard_reconciles_selected_address_change_and_all_cleanup_without_touching_profile`、`helper_guard_rejects_replay_stale_tamper_symlink_and_revoked_selected`、`helper_guard_writes_only_root_state_after_user_ancestor_symlink_swap`、`helper_server::tests::helper_backend_start_path_uses_verified_snapshot_shared_reconcile_and_fake_starter`、`helper_backend_start_path_rejects_revoked_stale_tampered_symlink_and_invalid_presets_without_starter`。
- 已执行：真实 Engine/DeviceRegistry SQLite（临时 profile）+ helper backend 公开 `start_gateway` 路径 + fake starter 验证改址重写、撤销/删除/失去 IPv4 fail-closed 删除 stale file、All 清理 stale、旧快照 Stale、篡改、symlink、generation 重放拒绝且不调用 starter；真实 root/TUN/手机 **UNEXECUTED**。

### 7.4 T3 真实 macOS 恢复事件源

- 改动：新增 `desktop/src/macos_events.rs`（NSWorkspace wake observer、SCDynamicStore 网络变化监听、`getifaddrs` LAN IP 快照 diff、`HelperPresenceMonitor` 独立 helper IPC/SMAppService 观察、400ms 去抖/合并与 single-flight runtime、可注入 source/health adapter）；`desktop/src/lifecycle.rs`/`app.rs`/`main.rs` 接入生产安装与轮询消费，恢复仍走 `apply_host_service_event` → `HostServiceExecutor::recover` fail-closed。
- 测试（`macos_events::tests`，14 个）：`app_dispatches_each_debounced_fake_event_as_exactly_one_recovery`、`coordinator_debounces_duplicates_into_one_recovery`、`coordinator_merges_burst_to_strongest_cause`、`coordinator_max_wait_caps_a_continuous_event_storm`、`helper_presence_monitor_edge_detects_crash_and_reregistration`、`helper_presence_baseline_is_not_reported_as_crash_or_registration`、`helper_presence_identity_change_between_reachable_samples_detects_restart`（旧 PID 消失、两次采样都 reachable 但 instance_id 变化仍发出 HelperExited+HelperRegistered）、`network_snapshot_diff_classifies_path_switch_and_lan_ip_change`、`recovery_events_map_to_existing_host_service_events`、`observed_wake_with_residual_report_ends_repair_needed_not_running`、`app_helper_registration_refreshes_without_synthesizing_recovery`、`fake_helper_health_adapter_crash_flows_to_one_app_recovery`、`app_without_injected_source_is_inert`、`lifecycle_poll_consumes_fake_source_and_dispatches_after_debounce`。健康样本现在携带 helper 实例身份（run-only 进程 `pid+start` id，由 helper status 签名响应返回），launchd KeepAlive 在采样间隙重启也会被发现。
- 已执行：macOS arm64 debug 测试二进制与主二进制链接成功，导出符号含 `_NSWorkspaceDidWakeNotification`、`_SCDynamicStore*`、`_getifaddrs`、`_objc_allocateClassPair`；fake source/adapter 测试通过。真实睡眠/唤醒、拔网、换 Wi‑Fi、LAN IP 变化、真实 helper crash/重注册系统回调 **UNEXECUTED**。

### 7.5 第 6 轮当前测试汇总

- `cargo test --locked --manifest-path desktop/Cargo.toml` → **92 helper + 205 main + 8 harness = 305 passed, 0 failed**
- `cargo test --locked --manifest-path crates/proxybot-engine/Cargo.toml --lib gateway::device_snapshot` → 2 passed
- `... --lib gateway::helper_service` → 19 passed
- `... --lib device_registry` → 4 passed
- `cargo fmt --manifest-path desktop/Cargo.toml --check` / `crates/Cargo.toml --check` → PASS（最终提交前复跑）

### 7.6 Codex 最终工件独立验收（MIN-95 Done）

* 同一最终 CI 工件（run `53226852663` / artifact `18436904123` / code head `cdc5731`）的打包 `ProxyBot.app` 在隔离 clean env 中独立运行，**40 PASS / 0 FAIL**：920/620 首页、键盘焦点陷阱、Cmd+1..6、四步向导、唯一测试 URL 的真实捕获、停止/恢复和重启全部通过。
* 已连接 Xiaomi MI 9（Android 11）能经 Wi‑Fi 访问宿主机 `192.168.3.207`。把手机真实全局代理指向最终打包应用内置 HTTP listener 后，手机 curl 与 Android 系统浏览器请求均产生 live capture；浏览器请求令 `traffic_total 2 → 3` 且无错误。验收后手机代理恢复 `:0`、临时应用已终止。
* 证据：`docs/product/ci-artifact-verification.md` §11 与 `docs/product/evidence/min95-96-round6-supervisor/`。因此 **MIN-95 的最终 head 打包 UI/键盘/窄窗/真实 bridge 与普通用户主流程完成，可置 Done**。
* 本验收只覆盖明文 HTTP 代理与打包 UI；透明网关/WireGuard/HTTPS-CA、稳定签名及干净外部 Mac 仍由 MIN-96/97/99/100 的外部矩阵保留。
