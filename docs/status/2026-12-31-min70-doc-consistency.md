# MIN-70 / MIN-84 T13 文档一致性修复（2026-12-31）

- **角色：** 文档一致性执行会话（DeepSeek Harness；监督者 Codex）
- **基线：** `main` `acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`
- **工作树/分支：** `.agents/worktrees/fix-min70-doc-consistency` -> `fix/min70-doc-consistency`
- **状态：** 仅本地工作树修改，**未 commit / 未 push**，待监督复核合并。
- **范围：** 只修复 MIN-70 与 MIN-84/T13 已登记的用户文档/内置引导一致性缺口；未改网络引擎、TLS 信任策略、系统设置或发布流程。

## 修复内容

### 1. Xiaomi/MIUI 用户 CA 完整安装路径

统一为 Xiaomi 10 / Android 13 实测路径：**设置 → 安全 → 更多安全设置 → 加密与凭据 → 安装证书 → CA 证书**，保留“其他厂商/Android 菜单可能不同”的提示和“不关闭安全警告、不 root”的限制。

覆盖位置：

- Desktop 内置 Setup/Guide：`desktop/src/guide.rs`（`ca_install_step`、`android_ca_note`）、`desktop/src/ca_qr.rs`（Setup CA 二维码说明）。
- Desktop 公开 CA 页：`crates/proxybot-engine/src/runtime/ca_page.rs`。
- Lite 公开 CA 页与 Web UI：`minimal/web/ca.html`、`minimal/web/index.html`、`minimal/src/web.rs`（CA 页模板注入与文案断言）。
- README：`README.md`、`README.zh-CN.md`、`minimal/README.md`、`desktop/README.md`。
- 用户文档：`docs/getting-started.md`、`docs/zh/getting-started.md`、`docs/index.md`、`docs/gateway-beta.md`。
- 单测/回归：`crates/proxybot-engine/src/runtime/ca_page.rs`、`crates/proxybot-engine/tests/min65_ca_page.rs`、`desktop/src/guide.rs`、`desktop/src/ca_qr.rs`、`minimal/src/web.rs`、`minimal/web/ui-regression.test.cjs`、`desktop/src/tests.rs`。

### 2. MIUI 旧代理缓存：必要时重启手机后重新验证

在显式代理清理/排障及公开 CA/Guide 位置补充条件式说明：Wi‑Fi 代理设为“无/关闭”后若 NetworkMonitor/浏览器仍走旧代理（仅切换 Wi‑Fi 可能无效），需重启手机清除缓存代理并确认联网恢复后才判定清理成功；不是所有设备必做，且不通过关闭/绕过 TLS 安全警告处理。

覆盖位置：

- Desktop Guide 排障步骤：`desktop/src/components.rs`；Guide 停止/恢复与 Android 说明：`desktop/src/guide.rs`。
- Desktop 公开 CA 页：`crates/proxybot-engine/src/runtime/ca_page.rs`。
- Lite 公开 CA 页与 Web UI 清理步骤：`minimal/web/ca.html`、`minimal/web/index.html`。
- README/用户文档：`README.md`、`README.zh-CN.md`、`minimal/README.md`、`docs/getting-started.md`、`docs/zh/getting-started.md`、`docs/gateway-beta.md`、`docs/index.md`、`desktop/README.md`。

### 3. Wi-Fi-only Gateway 手机侧静态 IP 前提

补全 Xiaomi/MIUI Android 13 实测设置：**Wi‑Fi 详情 → IP 设置 → 静态**，填写同网段且未被占用的手机 IP、路由器/网关 = Mac 局域网 IPv4、DNS = 原路由器/DHCP 下发的值，HTTP 代理 = 关闭、VPN = 关闭；测试后把 IP 设置改回 DHCP/自动并确认联网恢复。保留“手机侧无需 root/ADB、也不需要改路由器”和 Gateway 需要 macOS root/TUN/pf + 外部 GPL-3.0 sing-box、Desktop 不自提权的边界；显式 HTTP 代理路径仍只需手动 HTTP 代理并保持 DHCP/自动。

覆盖位置：

- Desktop 内置 Guide/Gateway 卡片：`desktop/src/guide.rs`、`desktop/src/components.rs`、`desktop/README.md`。
- Desktop 公开 CA 页：`crates/proxybot-engine/src/runtime/ca_page.rs`。
- Lite Web UI、公开 CA 页（服务端注入）与 CLI 帮助：`minimal/web/index.html`、`minimal/src/web.rs`、`minimal/src/main.rs`。
- README/用户文档：`README.md`、`README.zh-CN.md`、`minimal/README.md`、`docs/getting-started.md`、`docs/zh/getting-started.md`、`docs/gateway-beta.md`、`docs/index.md`、`docs/zh/index.md`、`docs/architecture.md`。

### 4. 版本声明与 unsigned Preview 边界

- 清除用户文档中残留的“下一版本/即将发布”式当前版本声明与旧 `latest 2.1.1` 声明，统一为已发布 **Lite CLI 2.2.0**（`minimal-v2.2.0`），并保留 2.1.1 作为历史证据。
- 更新 Desktop 当前发布说明为 **0.0.1 Preview 5**（`desktop-v0.0.1-preview.5`，2026-12-29，commit `acb8f2b`），明确 unsigned GitHub prerelease、仅 ad-hoc 完整性签名、未 Developer ID 签名、未公证，不是 stable/GA 且不声称 Apple 信任；`preview.4` 仅作为上一版 Preview 记录。
- 更新文件：`README.md`、`README.zh-CN.md`、`docs/desktop-release-notes.md`、`docs/gateway-beta.md`、`docs/index.md`、`docs/zh/index.md`、`docs/legal/sing-box.md`、`docs/legal/gateway-dependency-audit.md`、`docs/releasing.md`、`docs/roadmap.md`、`docs/release-checklist.md`、`minimal/README.md`、`docs/getting-started.md`、`docs/zh/getting-started.md`。

## 验证证据（仅 debug，无 release build/打包）

证据目录：`/private/tmp/proxybot-r16-min70-docs-2026-12-31/`

| 检查 | 结果 | 退出码 | 日志 |
| --- | --- | --- | --- |
| Node UI/CA 页回归 | **11 passed** | 0 | `node-ui-regression.log` |
| Node TLS hints | **5 passed** | 0 | `node-tls-hints.log` |
| Node curl | **12 pass / 0 fail** | 0 | `node-curl-test.log` |
| Engine `runtime::ca_page` 单测 | **3 passed** | 0 | `engine-ca-page.log` |
| Engine `min65_ca_page` 运行时集成 | **2 passed** | 0 | `engine-min65-ca-page.log` |
| Minimal `cargo test --locked` | **45 + 8 passed** | 0 | `minimal-cargo-test.log` |
| Desktop `cargo test --locked` | **77 + 8 passed** | 0 | `desktop-cargo-test.log` |
| `cargo fmt --check`（engine） | 通过 | 0 | `fmt-engine.log` |
| `cargo fmt --check`（desktop） | 通过 | 0 | `fmt-desktop.log` |
| `git diff --check` | 通过 | 0 | `git-diff-check.txt` |

说明：

- 测试通过 APFS CoW 克隆既有 debug `target/` 到本工作树运行，未写入主 checkout 的 `target/`，未运行任何 release build、`package.sh`、Desktop 打包或发布 gate。
- `minimal` 的 `cargo fmt --check` 仍报告 `minimal/src/main.rs` 既有的大段格式差异（模块顺序、`print_command_list` 缩进等）；本次未对无关代码执行全量 `cargo fmt`，改动行保持原有局部风格。
- Desktop 两条既有 headless 测试因 Gateway/Setup 文案变长后初始点击位置落在视口边缘失败；已修正测试辅助滚动等待（等待 doctor 结果稳定、滚动到实际可点击位置），未删除或放宽任何文案/可见性断言。最终 Desktop 77+8 全通过。

## 全仓搜索残留与保留的历史例外

搜索日志：`search-audit-current.log`、`search-audit-version.log`。

- 当前用户文档/源码中，MIUI CA 完整路径、MIUI 旧代理缓存/必要时重启、Gateway 静态 IP/DHCP 恢复、Lite 2.2.0 与 Desktop Preview 5 unsigned 声明均已覆盖上述位置。
- **保留不改的历史记录/证据：**
  - `docs/status/*`（含 2026-12-28 MIN-68 实机报告等）与 `docs/status/evidence/*`：历史证据，记录当时缺口/旧 UI，不改写。
  - `docs/history/*`、`docs/adr/*`：历史设计与决策记录。
  - `HANDOFF.md` 中 2.0.x/2.1.0/2.1.1 交接章节里的“当时最新版本”声明：历史交接快照，不改写。
  - `minimal/CHANGELOG.md`、`docs/release-checklist.md` 历史 2.1.1 章节、`docs/gateway-release-notes.md`、`docs/gateway-release-acceptance-matrix.md`、`docs/desktop-release-contract.md`、`docs/releasing.md`、`docs/profile-lease-protocol.md` 中作为历史版本/兼容示例的 `2.1.1`：保留。
  - `docs/desktop-release-notes.md` 中 `preview.4` 作为上一版 Preview 的比较记录：保留；当前发布只标 `preview.5` unsigned。
  - `.github/scripts/m11-clean-host-validation.sh`、`.github/workflows/m11-clean-host-validation.yml`：专门验证已发布历史 `minimal-v2.1.1` 资产，保留。
  - `crates/proxybot-engine` 多个契约测试以 `2.1.1` 作为历史 profile/app_version fixture，不构成当前 release 声明。

## 产品边界复核

- 未修改网络引擎、TLS 信任策略、系统设置或发布流程。
- 保留安全限制：用户 CA 手动安装、不 root、不关闭/忽略安全警告；证书固定/部分 OEM 浏览器/TLS 失败不绕过。
- 保留 Gateway 诚实边界：仅 macOS Beta 透明 SingBox/TUN/pf 路径；需要 macOS root/TUN/pf 与外部 GPL-3.0 sing-box（不捆绑、不自提权）；WireGuard 仍是明确的高级/开发者 VPN opt-in，不是 Wi-Fi-only 网关。
- 保留显式代理边界：只需手动 HTTP 代理并保持 DHCP/自动；静态 IP 仅为 Wi-Fi-only Gateway 手机侧前提，测试后恢复 DHCP/自动。
- 保留 CA 私钥边界：公开 `ca.crt` 可传，`ca.key`/私钥/peer 配置永不分发；公开 CA 页只服务 `/` 与 `/ca.crt`。
- 版本边界：Lite CLI 2.2.0 为已发布 unsigned 社区版；Desktop 0.0.1 Preview 5 为 unsigned GitHub prerelease，仅 ad-hoc 完整性签名，未公证，不声称 stable/GA/Apple 信任。

## 状态建议

- **MIN-70：** 四项已登记文档缺口已在本工作树修复且相关测试通过；因 diff 未 commit/push，建议待监督复核合并后再标 Done。
- **MIN-84/T13：** 仍保持 **In Progress**。本次仅覆盖已登记文档一致性缺口；T13 的人工物理键盘/焦点/中文 IME/读屏等项仍未执行，最终候选二进制与全矩阵复验也未由本次完成。
