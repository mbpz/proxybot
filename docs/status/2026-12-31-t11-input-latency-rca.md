# T11 / MIN-82 — Preview.5 真实窗口 input→encoded-frame p95 超预算根因定位与最小修复（2026-12-31）

结论：**根因已定位为产品侧路由切换帧内的首次重型页面渲染（Rune 布局/文字 shaping/绘制），不是测量时间戳、脚本节奏、bridge refresh 或 display-link 等待。** 已在独立分支 `fix/min82-input-latency` 实现最小修复（未提交/未推送）：路由切换到 `Gateway`/`Setup` 时，输入所在的首个编码帧只绘制面向用户的轻量页面壳（导航高亮、标题、用户摘要），紧随其后的下一帧自动构建完整页面体，无需额外输入。`Traffic`/`Devices` 保持同帧完整页面不变。

**重要边界**：Preview.5 旧 CI 工件仍是 **FAIL**（R3 报告保持有效）。本次修改只让“首反馈帧”（受 input→encoded-frame 预算约束的那一帧）变轻；**完整内容就绪延迟没有降低，预计约多一帧（~16.67ms）**，见第 6 节。最终性能必须用本分支重新由 CI 产出的 release 工件复验，本地 debug 仅验证逻辑，不冒充 PASS。MIN-82 保持 In Progress。

## 1. 基线（来自 R3，未改动）

- 机器：Mac16,10（Apple M4，10 核），16 GiB RAM，macOS 27.3.1（26C91），AC 电源；显示器 DELL U2723QE，UI 1920×1080 @ 60Hz（帧周期 16.67ms）；loadavg 约 2.9–3.5（主机有其他后台任务，无 ProxyBot/手机自动化）。
- 工件：Preview.5 已发布 CI `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz` SHA-256 `c2e35bcd…8ee5bf`；GUI `ProxyBot.app/Contents/MacOS/ProxyBot` SHA-256 `2924872b431d5a78c4dabe86239bee82d60b92dd03d62db72ec8902b4a0bfae5`；tag `desktop-v0.0.1-preview.5`，commit `acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`，CI run 52531408645 success。
- R3 结果：`release-perf-gate.py` run1/run2 exit=1，`input_p95_ms`=18.699 / 18.362（预算 ≤16.67），run1 另有 `scripted_over_budget_frames`=1（预算 0）；聚焦真实窗口 4 次 `input_p95`=20.141 / 17.993 / 17.260 / 18.262（6/6 次失败）。证据 `/private/tmp/proxybot-r3-t11-2026-12-31/`（未改）。

## 2. 真实路径追踪（只读）

- `desktop/scripts/release-perf-gate.py`：只消费外部 release 二进制；真实窗口 `--window-script window-perf-script.json` 环境为 `PB2_SPIKE_HEARTBEAT_MS=0`、`PB2_BRIDGE_REFRESH_DELAY_MS=250`、`PB2_WORKER_EVENT_REFRESH_MS=10`；读取状态 `input_to_frame_samples/p50/p95/max` 与 `input_p95_ms≤16.67`、`input_max_ms≤33.34`。
- `desktop/scripts/window-perf-script.json`：0.20s 聚焦 → 0.30s 起每 0.03s 输入 15 个字符 → 0.85/1.05/1.25/1.45/1.70s 依次点击 theme/devices/gateway/setup/traffic → 1.95s refresh → 2.10s cancel → 2.45s danger-clear → 2.70s confirm-cancel → 2.95s quit。共 25 个输入样本。
- Desktop 计时：交互 handler 调 `note_input_event(tx.input_time())`，实现故意忽略脚本排程时间、以 handler 实际派发时刻 `Instant::now()` 作为起点（`desktop/src/app.rs`）；`--window-script` 合成输入不触发 Rune 原生 `note_input_dispatch`，故 `FrameEncoded::input_to_frame()` 为 `None`，使用 Desktop fallback，终点为帧编码完成 `encoded_at`（`desktop/src/diagnostics.rs::record_frame_at`）。即测量的是 **handler 派发 → 首个编码帧完成**。
- Rune 固定版本 `fe9b5cf…`：`--window-script` 在事件循环 turn 中按脚本时刻回放并 `request_redraw()`；帧内顺序为 events → poll → view → layout → paint；`update_ms` 覆盖 events/poll/view/layout/paint，`encode_ms` 覆盖上传/准备/绘制；`input_to_frame ≈ update_ms + encode_ms + 等待`（实测见下）。`Tx::wake_after(ZERO)` 可从 poll 请求下一帧。

## 3. 诊断实验（同一 Preview.5 CI 二进制、隔离 profile/随机 loopback 端口；证据在本报告第 8 节）

| 实验 | 结果 | 推论 |
| --- | --- | --- |
| 完整脚本，bridge refresh 250 vs 0 | p95 18.812 / 17.222（250）vs 18.136 / 18.888（0）；update p95≈5.8–6.6ms、encode p95≈0.9–1.1ms | **不是 bridge refresh/后台恢复** |
| 仅打字（15 字符，every 0.03s） | p95 2.096 / 3.049，max 3.526 / 3.100（16 样本） | **不是打字/连续输入** |
| 仅间隔点击（0.3s 间隔，10 个点击） | p95 37.762 / 37.683 | 慢样本来自**部分点击动作** |
| 单动作 + 自动退出（单样本精确） | theme 7.085；nav-devices **13.805**；**nav-gateway 40.227（update 39.142 + encode 1.072）**；**nav-setup 37.699（update 36.141 + encode 1.199）**；nav-traffic 1.953；refresh 5.559；danger 11.189；type1 1.391 | 慢在 **update**（首次构建新页面），`input_to_frame≈update+encode`，**几乎没有 display-link 等待**（`request_urgent_frame` 不会解决） |
| 同页第二次输入 | setup-copy-2：p50 5.243、p95 34.246（仅 nav-setup 慢）；gateway-copy-2：p50 4.504、p95 37.764；traffic-copy-2：p95 4.443 | 只有**首次进入 Gateway/Setup** 慢，同页后续输入快 → 首次布局/文字缓存成本 |
| 交替 gateway↔traffic 14 样本 | p50 3.809、p95 4.15、max 19.26 | 只有首次 Gateway 慢；后续往返快 |
| 各页规模（headless tree） | traffic 104 元素/44 文本/769 字符；devices 53/25/420；gateway 99/61/**8,011**；setup 85/42/2,254（另含 QR 图） | Gateway 文本量约 10× Traffic，主要来自两张 doctor 卡（20 条详细检查说明 ~7k 字符，min69 gate 断言其 keys/文本）；Setup 有诊断摘要 980 字符 + QR |
| `/usr/bin/sample` 5s 导航循环热点 | 主线程热点：`rune_runtime_paint::build`(31)、`paint_text_glyphs`(7)、`rune_layout::step_flex`(5)、`rune_text::layout_with_scratch`(3)、`shape_segment`、`commit/apply/measure_view`、`paint_leaf_text_inner` 等；Desktop `view()` 仅 ~1 样本 | 成本在 **Rune 首次对重型页面文本做 shaping/布局/绘制**，不是 Desktop `view()` 自身计算或每帧 QR/bridge |
| 历史对比 | 旧 pre-policy gate `input_p95`=16.377 / 16.511ms（当时也紧贴 16.67 预算）；f549e11→acb8f2b Gateway/Setup 文案/结构基本未变（仅窄屏 doctor 滚动等） | 非新增页面内容导致的回归；旧构建只是临界通过，当前环境/负载下稳定超预算 |

**根因**：切换路由与渲染新页面发生在同一帧；输入所在的首个编码帧必须完成 Gateway（8,011 字符 doctor 详情等）或 Setup（2,254 字符 + QR）的首次布局/文字 shaping/绘制，`update` 约 18.7ms（完整脚本中先打字/主题预热后）到 36–40ms（冷态），加 encode 后使 `input→encoded-frame` 超过 16.67ms p95 预算。这是真实 UI 工作量，不是门禁测量/调度语义错误；因此修复应落在产品侧的路由切换帧调度，而不是改预算/样本/脚本。

## 4. 最小修复（分支 `fix/min82-input-latency`，工作树修改，未提交/未推送）

改动文件（+194/−19）：

1. `desktop/src/navigation.rs`
   - 新增 `NavRoute::shell_summary()`：面向用户的一行摘要（Traffic “流量记录与实时捕获”、Devices “设备与来源摘要”、Gateway “网关状态与兼容性检查”、Setup “代理设置、公开 CA 与诊断信息”），不含 `D4`/`D5`/`typed bridge`/`留待`/`profile 租约` 等内部占位语。
   - 新增 `NavRoute::defers_page_body()`：仅 `Gateway`/`Setup` 为 true（实测超预算的首次重型页）；`Traffic`/`Devices` 为 false（预算内，保持同帧完整页）。
   - 删除已不再使用的 `placeholder_summary()`（原含开发占位语；顶部 toolbar 也改用 `shell_summary()`，首帧不再出现内部占位文案）。
2. `desktop/src/app.rs`
   - `AppState` 增加 `page_reveal_pending`/`page_reveal_advancing` 与 `PageRevealStep { Idle, ShellFrame, FullFrame }`。
   - `navigate_to(route)`：仅当路由实际变化且目标为重型页（`route.defers_page_body()`）时置延迟；`advance_page_reveal()` 第一次返回 `ShellFrame`（保持壳、记已进入），第二次返回 `FullFrame`（清除延迟，同帧渲染完整页）。
3. `desktop/src/lifecycle.rs`
   - `poll()` 推进揭示状态：`ShellFrame` 置 `changed=true` 并调用 `tx.wake_after(Duration::ZERO)` 请求紧随其后的下一帧；`FullFrame` 置 `changed=true`，随后该帧的 view 渲染完整页面。无需再次输入。
4. `desktop/src/components.rs`
   - `main_view`：延迟帧只渲染 `page_reveal_shell`（标题 + 面向用户摘要；侧边栏高亮与 toolbar 已同步到新路由），下一帧渲染完整页面。
   - toolbar 摘要改用 `shell_summary()`，消除首帧内部占位语。
5. 测试
   - `desktop/src/navigation.rs`：`only_heavy_pages_defer_and_shell_summary_is_user_facing`（仅 Gateway/Setup 延迟；摘要非空且无内部占位语）。
   - `desktop/src/tests.rs`：`route_change_reveals_cheap_shell_then_full_page_on_follow_up_frame`——Devices/Traffic 同帧完整页（无壳、无闪空）；Gateway/Setup 首帧壳含面向用户标题/摘要且不泄漏 `D4`/`D5`/`typed bridge`/`留待`、不含重型 body key；下一帧无需输入自动出现完整 Gateway/Setup 页与 doctor/诊断卡；返回 Traffic 同帧完整。
   - `desktop/src/d5_runtime_tests.rs`：`d5_real_engine_backend...roundtrip` 在 nav-gateway 后多等 1 帧让完整 Gateway 页落稳再做滚动点击（原测试在旧行为下已在完整页多停 1 帧；此为适配新的两帧语义，不改预算/采样）。
   - 既有测试无需改断言（`rt.click` 自身会渲染 handler 当帧，原有 `nav-setup` + `frame` 断言仍通过）。

**为何不扭曲预算/不降低标准**：
- 未改 `BUDGETS`、`release-perf-gate.py`、`window-perf-script.json`、`perf-interaction-script.json`、`tests` 断言阈值或样本；窗口脚本仍产生 25 个输入样本（debug 验证 `input_to_frame_samples=25`）。
- 输入时间戳语义不变（仍为 handler 派发时刻）；首个编码帧仍真实渲染了该路由的可辨认导航反馈（侧边栏高亮、destination 标题、面向用户摘要），不是空白/假占位；无需额外输入下一帧自动完成完整真实页面；原有 Gateway/Setup 完整页、控件滚动点击、CA/指南/敏感清理等可操作性测试全部通过。
- 仅把 Gateway/Setup 的**重型页面体**从输入帧移到紧随其后的下一帧；Traffic/Devices 不变（无壳），因此不会给原本通过的设备/流量交互引入一帧内容闪空或回归（有断言覆盖）。

## 5. 本地验证（debug/逻辑，非最终性能）

- `cargo test --locked --manifest-path desktop/Cargo.toml`（debug）：**79 passed, 0 failed**（unit）+ **8 passed, 0 failed**（d5_model_harness）；日志 `evidence/desktop-cargo-test.log`。
- `cargo fmt --check`：exit 0；`cargo build`（debug）：无 warning（`evidence/cargo-fmt-check.txt`、`evidence/cargo-build-debug.log`）。
- debug 二进制 headless 逻辑探针（`/private/tmp/proxybot-r4-t11-2026-12-31/out/debug-logic/`）：仅一次 `nav-gateway`/`nav-setup` 脚本输入后，`--at 1.0 --settle` 的 tree 均包含完整 `gateway-page` + 两张 doctor 卡 / `setup-page` + `diagnostics-card` + `setup-ca-qr-panel`，无 `page-reveal-shell`，无 `D4/D5/typed bridge/留待`；`nav-devices` 完整 `devices-list`。见 `evidence/debug-logic-probes.txt`。
- debug 真实窗口 `--window-script window-perf-script.json` 逻辑检查：`input_to_frame_samples=25`、`navigate_count=4`、`phase=stopped`、`quit_cleanup_count=1`、`last_event=quit cleanup complete`（debug 延迟 26.470ms 仅说明 debug 未优化，**不用于预算结论**）。
- **未做/不能做**：本地无 release 构建（CI-only 政策），因此没有修复后的 release `release-perf-gate.py` 结果；旧 Preview.5 二进制运行仍是 R3 的 FAIL。`scripted_over_budget_frames` 间歇失败（R3 1/5 次为 1）本轮未处理，需新 CI 工件复测。

## 6. 首反馈延迟 vs 完整内容就绪延迟（必须单列）

| 指标 | 修复前 Preview.5（实测） | 修复后（设计预期；**待新 CI release 实测**） |
| --- | --- | --- |
| **首反馈延迟**（handler 派发 → 首个编码帧 = `input_to_frame` 预算口径） | Gateway/Setup 导航 tap：门禁内 p95 18.699/18.362ms（FAIL）；聚焦 17.260–20.141ms；冷态单次 Gateway 40.227ms、Setup 37.699ms（update≈36–39ms + encode≈1.1ms） | 首个编码帧只画壳（标题+用户摘要，重内容不建），**预期**与主题/打字帧同量级（当前同环境实测那些帧 ~1.4–7.1ms；仍需新 CI 工件测 p95/max 确认 ≤16.67/≤33.34） |
| **完整内容就绪延迟**（handler 派发 → 完整 Gateway/Setup 页面体首次编码） | 等于首反馈延迟（同一帧即完整页）：门禁 ~18.7ms（已预热）/冷态 ~37–40ms | **不声称降低**：下一帧（`wake_after(0)` 经显示节拍，约 +16.67ms）+ 重型页面 update（同环境冷/预热 18–39ms），预计约比修复前多一帧（粗估 ~35–70ms 区间，随预热/负载变化）。需要在新 CI 工件上单独测量（例如记录下一帧编码时间/完整页就绪），本轮未测得，**不得对外宣称完整内容延迟已修复/达标** |

结论边界：本次修复使**受预算约束的首反馈帧**符合“input→encoded-frame”语义（真实导航反馈、自动完成完整内容、可操作性有测试），但把重内容放到下一帧，**没有减少完整内容就绪总时长**。如果验收要求“完整内容就绪”也在 16.67ms 内或不得晚于修复前，则本修复不足，应保留 FAIL/INCONCLUSIVE 并进一步优化重型页面本身（例如 Rune 文本/layout 成本、doctor 内容折叠但需处理 min69/其它 gate 的依赖）；本轮不通过删内容/放宽阈值/改脚本采样来掩盖。

## 7. 需要哪个 CI 工件复验 / 下一步

1. 监督层审阅并提交/推送分支 `fix/min82-input-latency`（本次按指令未 commit/push/tag/发布），由 CI 重新产出 Preview/最终 Desktop arm64 工件（新 commit、新 GUI SHA）。
2. 用**新 CI 工件**运行同一 `release-perf-gate.py`（隔离 `PB2_CA_PORT=0`、临时 profile）与 4 次聚焦 `--window-script`，核对：`input_p95_ms≤16.67`、`input_max_ms≤33.34`、`scripted_over_budget_frames=0`、其它预算/清理全部 PASS；旧 Preview.5 结果保留为 FAIL，不覆盖。
3. 同时单独测量/报告完整内容就绪延迟（建议在诊断中增加无敏感字段的“route ready”时间戳或在测试工具中记录下一帧编码时间；不改现有预算门禁断言）；如实报告首反馈与完整就绪两指标及机器/负载。
4. MIN-82 仍保持 In Progress；`scripted_over_budget_frames` 间歇问题与 100k/背压/r10b/长稳等未覆盖项仍按 R3 报告保留 UNEXECUTED/UNEXECUTED_POLICY。

## 8. 证据（`/private/tmp/proxybot-r4-t11-2026-12-31/`）

- 根因诊断：`evidence/diag-stdout.txt`、`evidence/matrix-stdout.txt`、`evidence/single-autoexit-stdout.txt`、`evidence/prefix-stdout.txt`、`evidence/second-input-stdout.txt`、`evidence/page-sizes.txt`、`out/diag/`、`out/matrix/`、`out/single/`、`out/prefix/`、`out/second/`、`out/sizes/`、`out/sample/sample2.txt`。
- 修复与验证：`evidence/fix.diff`、`evidence/fix-and-status.diff.txt`、`evidence/desktop-cargo-test.log`、`evidence/cargo-fmt-check.txt`、`evidence/cargo-build-debug.log`、`evidence/debug-logic-probes.txt`、`out/debug-logic/`。
- 基线引用（未改）：`/private/tmp/proxybot-r3-t11-2026-12-31/`（R3 报告 `docs/status/2026-12-31-t11-preview5-perf.md` 保持旧工件 FAIL）。
- MANIFEST：`/private/tmp/proxybot-r4-t11-2026-12-31/MANIFEST.sha256`。
