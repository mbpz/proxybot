# R12 / T02：d5 并行 debug 测试 flake 定位与最小修复

- 日期：2026-12-31（Asia/Shanghai）
- 当前任务：R12（MIN-73 / FULLTEST-T02 后续稳定性修复）
- main 基线：`acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`
- 修复分支/worktree：`fix/t02-d5-parallel-stability` -> `.agents/worktrees/fix-t02-d5-parallel-stability`（HEAD `acb8f2b`，uncommitted diff，待监督复核）
- 结论：**已定位并仅修复测试侧竞态**；main 基线与 PR #50 快照分别用同一补丁验证，默认并行 `cargo test --locked` 各 **10/10 全绿**；未改产品源码、未改 PR #50/#51、未 commit/push、未 release/打包。T02 仍因 min53/min55/min65 的 `BLOCKED_POLICY` 等保持 In Progress。

## 根因（两个独立测试竞态）

基线 12 次默认并行全量 debug suite 复现 **3/12 失败**，命中两种不同表现，与 T02 之前记录一致：

1. **布局稳定前滚动/点击竞态**（`OUT/logs/pre-fix-run-04.log`）：
   - 失败：`d5_runtime_tests.rs:1488` `cannot click "d5-gateway-start-wireguard": element box [218, 1089, 158.92188, 27] ... clipped outside visible bounds [206, 104, 698, 514]`。
   - `scroll_gateway_until_visible` 读取的是当前已呈现 frame 的 `element.visible`；`rt.click(key)` -> `try_click` 会先 `settle_and_frame()`（再推进一帧并处理 bridge 事件）再计算点击点。进入 Gateway 后发出的 `D5GatewayStatus` 与两个 `D5GatewayDoctor` 响应异步到达，doctor 报告渲染会改变 `gateway-scroll` 内容高度；若响应在 helper 判可见之后、click 再 settle 的 frame 中到达，按钮被重新布局推回视口外，click 因裁剪失败。
   - 产品侧 `gateway-scroll` 外层滚动与控件本身未被永久裁剪（min69 真实工件 gate 已覆盖 920/640/620 滚动可达）；这是测试在异步数据落定前点击的时序问题。

2. **瞬时错误被自动 status 刷新清空**（`OUT/logs/pre-fix-run-03.log`、`pre-fix-run-07.log`）：
   - 失败：`D5 runtime condition timed out ... gateway_error=None ... last=gateway doctor updated: wireguard`（等待 `d5_gateway.last_error().is_some()` 超时）。
   - `D5BridgeEvent::GatewayControl` 错误分支先 `d5_gateway.apply_error(error)` 并设置 `AppState.last_error`，随后立即发起 `request_d5_gateway_status()` 与两个 doctor；`GatewayPage::apply_status` 会清空 model `last_error`（`d5_models` 既有测试明确断言这一语义）。`BRIDGE_POLL_BATCH = 4`，同一 `poll` frame 可一次 drain 控制错误 + status 响应（+ doctor），于是测试只等 model 的瞬时 `last_error` 会错过错误。
   - 该竞态在 **PR #50（0107839）** 上正是此前 2/4 的失败指纹，在 main 基线也能复现；错误本身仍通过持久 `AppState.last_error`、toast 与 diagnostics 保留，属于测试等待了瞬时状态，而非没有产生 typed error。

## 最小修改（仅测试）

文件：`desktop/src/d5_runtime_tests.rs`（`+32 / -2`，见 `OUT/fix.diff`）；不修改产品代码、不改无关测试、不取消/放宽断言：

- 新增 `gateway_observations_settled(state)`：要求连接 Connected、`health_label != "unknown"`，且 SingBox/WireGuard 两个 doctor 各自已有 report 或 error。
- `scroll_gateway_until_visible` 开始处等待 `gateway_observations_settled` 并再推进一帧，确保 status/doctor 异步布局已落定后再滚动；随后仍按原可见性谓词滚动并原样调用 `rt.click`，不重试 click、不增加 sleep、不改 timeout。
- 新增 `gateway_control_error(state)`：优先返回 `d5_gateway.last_error()`，若已被 status 刷新清空则回退到持久的 `AppState.last_error`。目标测试等待该错误包含 `gateway host program is not configured`；原有断言（消息包含 `PROXYBOT_GATEWAY_HOST_PROGRAM` 与 `Resources/bin/proxybot`、health 非 Running、`last_control_outcome` 仍为 none）全部保留。

**判定：修复的是测试竞态，不是产品裁剪/产品事件丢失。** 没有扩大重构；若未来产品希望控制失败卡片在自动 status 刷新后仍保留，应作为独立 UX 决策，不在本包处理。

## 验证结果

| 阶段 | 命令（默认并行） | 结果 | 日志 |
| --- | --- | --- | --- |
| 修复前 main `acb8f2b` | `cargo test --locked --manifest-path desktop/Cargo.toml` ×12 | **9 pass / 3 fail**（2 超时错误被清空，1 裁剪点击） | `OUT/logs/pre-fix-run-01..12.log`、`pre-fix-exit-codes.txt` |
| 修复后 main worktree | 同上 ×10 | **10/10 PASS**（每次 77+8 passed） | `OUT/logs/post-fix-full-run-01..10.log`、`post-fix-full-exit-codes.txt` |
| 修复后目标用例 | `cargo test --locked --manifest-path desktop/Cargo.toml d5_runtime_tests::d5_real_engine_backend_headless_devices_setup_gateway_roundtrip -- --exact` ×10 | **10/10 PASS** | `OUT/logs/targeted-after-fix-01..10.log` |
| 修复后 clippy | `cargo clippy --locked --manifest-path desktop/Cargo.toml --all-targets -- -D warnings` | **PASS rc=0** | `OUT/logs/post-fix-clippy.log` |
| 修复后 fmt | `cargo fmt --manifest-path desktop/Cargo.toml -- --check` | **PASS rc=0** | `OUT/logs/post-fix-fmt.log` |
| PR #50 快照兼容 | 临时 detached worktree `0107839` 应用同一 `fix.diff` 后，全量默认并行 ×10 | **10/10 PASS**（每次 79+8 passed）；`git apply --check` PASS | `OUT/logs/pr50-compat-run-01..10.log`、`pr50-compat-exit-codes.txt`、`OUT/pr50-compat-applied.diff` |

- PR #50 兼容 worktree 仅用于验证，验证后已 `git worktree remove --force` 删除；**未修改 PR #50 分支/工作区**，未 commit/push。补丁可直接迁移：PR #50 合入/变基时携带同一 `d5_runtime_tests.rs` 测试侧补丁即可；无需单独改产品实现。兼容快照 10/10 也表明错误持久化等待修复了 PR #50 的 `gateway_error=None` 超时竞态。
- 所有运行均为 debug，`CARGO_TARGET_DIR=/Users/doug/ai/system/proxybot/desktop/target` 复用现有 debug target；未执行 `--release`、未打包、未生成 App/tarball、未触碰正式 profile。

## 剩余 T02 阻塞（与本次修复无关）

- `min53-gateway-sidecar-gate.py`、`min55-wg-profile-gate.py`、`min65-ca-page-gate.py` 内部调用 `desktop_release_package.py package`，按 CI-only 政策记 `BLOCKED_POLICY`，需增加“只读复用已发布工件”模式或在 CI 打包 job 内执行后再验收。
- root/SingBox/TUN/pf、真实 WireGuard 真机、物理手机/PIN/Gateway 真机、Developer ID/公证/Gatekeeper、真实用户 Applications/profile 属环境/其他 issue 范围（min69 已如实 BLOCKED，不写 PASS）。
- 本修复 diff 尚待监督复核并决定是否进入 PR；合入并重跑后，T02 的 debug 测试 blocker 方可解除；在上述 policy gate 完成前 T02 保持 In Progress。

## 证据目录

`/private/tmp/proxybot-r12-t02-stability-2026-12-31`：`fix.diff`、`pr50-compat-applied.diff`、`logs/`（12 次 pre-fix、10 次 post-fix 全量、10 次目标用例、10 次 PR50 兼容、clippy/fmt、host/source 信息）、`MANIFEST.sha256`；本报告副本在 `OUT/T02-D5-STABILITY-FIX.md`。证据与源文件一并保留 diff 供监督复核。
