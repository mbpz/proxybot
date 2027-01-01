# MIN-82 D10 — 最终 main `5dc8389` `scripted_over_budget_frames` 间歇失败 RCA（2026-12-31）

执行：DeepSeek Harness D10（监督：Codex）。最终 main `5dc8389`（PR #55–#60 已合并）。
**结论：现有证据不支持把该失败归因于 PR #59 的 `wrap_anywhere` 或 PR #56 的文案布局改动；不盲改，未改源码、未开 PR。**
单帧超预算（`scripted_over_budget_frames=1`）在**基线 7e74494 二进制**上同样高频复现，且 final 与基线的 scripted 帧分布（p95/p99/mean）在统计上无差异。超预算帧定位为 `perf-interaction-script.json` 在 1.75s 的**首次 `nav-gateway` 导航帧**：该帧在 final 与基线中都约 8ms 量级、偶发 >16.67ms（预算 0）。Rune headless 的 `ui_ms` 是墙钟耗时（`frame_start.elapsed()`），单次调度抢占即可把一帧推过 16.67ms，这是单帧偶发超预算的直接候选机制（尚无逐帧 profile 不能最终定案）。
**边界**：未修改最终 main、未本地 release build/package、未真机/ADB/TCC；D4 保留的 `perf-run1..4` 失败日志未删除、未覆盖；未声称性能恢复。

**监督收敛结论（MIN-82 状态）**：`scripted_over_budget_frames=1` 是**真实存在的间歇硬失败**（预算 0，不能标 PASS），同时是 **7e74494 已存在、5dc8389 未显著改变的尾延迟缺陷**，不是 PR #59/#56 引入的回归。停止扩测，不盲改代码。

### 关键样本与 Setup 导航帧证据

| 脚本变体 | final 5dc8389 | 基线 7e74494 |
| --- | --- | --- |
| 完整脚本（含 1.75s nav-gateway + 1.95s nav-setup） | N=20，over-budget 16/20；p95 中位 1.844ms、p99 中位 8.595ms、mean 中位 0.483ms | N=20，16/20；p95 1.781 / p99 8.482 / mean 0.468 |
| cut-1.90（事件截断至 nav-gateway，不含 nav-setup） | N=20，11/20；p99 中位 8.415ms（初测 N=8 为 8/8） | N=20，19/20；p99 中位 8.636ms（初测 N=8 为 6/8） |
| cut-2.10（含 1.95s nav-setup） | N=8，7/8；p99 中位 8.620ms、p95 1.789ms | N=8，6/8；p99 中位 8.511ms、p95 1.719ms |
| cut-1.60 / cut-1.70（导航前） | 各 N=8，0/8；p99 中位 3.464 / 3.710ms | 各 N=8，0/8；p99 中位 3.936 / 3.647ms |

- **Setup 导航帧**：cut-2.10 在 1.95s 加入 `nav-setup` 后，final 7/8、基线 6/8 仍出现单帧超预算，p99 中位 8.620 vs 8.511ms（与 cut-1.90 的 8.322/8.721 同量级）；因此 Setup 导航帧属于同一既有重型页面尾延迟面，但现有门禁日志只有 count/p99、没有逐帧 index，**不能把单个超预算帧单独归因到 Setup 或 Gateway**。既有 T11 真实窗口记录还显示首次 `nav-setup` 约 37.7ms（update 36.1ms），支持 Setup 首次渲染是重型页面路径（不同测量口径，仅作旁证）。
- **wrap_anywhere 因果结论**：基线 7e74494 对 doctor check/overall、gateway last-outcome/timeline/peers 等正常文本仍用 `wrap()`，在同一 scripted 场景下超预算频率不低（完整脚本 16/20 = final 16/20；cut-1.90 19/20 ≥ final 11/20），p95/p99/mean 无系统性差异。PR #59 新增的 `wrap_anywhere` 主要服务于错误/toast 无空格文本且不在该脚本正常路径上；正常文本改 `wrap_anywhere` 没有可测量的回归贡献。**因果置信度：高——不归因 PR #59/#56；不盲改 `wrap`。** 中置信：超预算单帧是早期页面导航帧（~8ms 典型、偶发 >16.67ms 墙钟）的调度/尾延迟。
- **可执行后继方案**：
  1. 在 CI-only trial 构建启用 Rune `frame-profile`（`RUNE_FRAME_LOG`）或等价逐帧只读日志，对 5dc8389 与 7e74494 工件各 N≥10 运行 `perf-interaction-script.json`，记录超预算帧 index、`update_ms/encode_ms/thread_cpu_ms` 与 `view/commit/layout/shape/paint` 阶段，判定是墙钟抢占还是真实 CPU 超预算。
  2. 若真实 CPU 超预算，针对首次 Gateway/Setup 首帧（doctor 卡约 20 条检查 ~7k 文本的 shaping/layout、页面首次构建）优化，例如复用 T11 的“首帧轻壳、下一帧完整页”或减少首帧文本布局；不改预算/脚本/样本。
  3. 若 thread CPU 仍约 8ms，则单帧失败属墙钟测时/调度噪声，是否调整门禁口径（thread CPU 或容忍偶发单帧）必须经监督批准，不能用于掩盖真实回归。
  4. 任何改动后必须用新 CI 工件重跑原预算完整 `release-perf-gate.py` 多轮并保留所有失败轮；拿到新 CI 工件前 5dc8389 保持真实间歇硬失败，不改写为 PASS。

## 1. 问题与保留证据

- 最终 main `5dc8389` 的 CI-only Desktop trial 工件 run `52909773941` / artifact `18307356713` / GUI SHA-256 `b0237f64…`，D4 在 quiet 隔离下 4 轮完整 `release-perf-gate.py`：run1、run3 仅 `scripted_over_budget_frames=1`（预算 0）FAIL；run2、run4 PASS；scripted p95 约 1.8ms，其余预算全过。
- 原始日志（保留未改）：`/private/tmp/proxybot-dsh-d4-5dc8389/out/perf/perf-run{1..4}/`、`/private/tmp/proxybot-dsh-d4-5dc8389/logs/perf-exit-codes.txt`、`/private/tmp/proxybot-dsh-d4-5dc8389/REPORT.md`。
- 基线 7e74494 证据（未改）：`/private/tmp/proxybot-r18-postmerge-2026-12-31/out/perf-run1..2/`（两轮均 0 超预算，p99 7.836 / 7.955 ms）；基线二进制 `4ebc007a…` 位于 `/private/tmp/proxybot-r18-postmerge-2026-12-31/b/artifact-download/desktop-trial-macos-arm64/proxybot-desktop-trial-macos-arm64`。

## 2. 源码差异审查（7e74494..5dc8389）

- **PR #59（`2c2db56` / `27d5289`）** `desktop/src/components.rs`、`desktop/src/dialogs.rs`：
  - 错误/长文本表面：`snapshot_banner` 错误、`traffic-error`、`traffic-export-error`、`detail-error`、`d5-devices-error`、`d5-gateway-error`、`d5-gateway-recovery-error-*`、`d5-setup-error`、toast 文本，`wrap()` → `wrap_anywhere()`（符合 PR 目的：无空格长 URL/token 不横向溢出）。
  - **正常文本也被一并改了**：`doctor_overall_element`（`*-overall`）、`doctor_check_elements`（doctor 各检查行）、`d5-gateway-last-outcome`、`d5-gateway-timeline-*`、`d5-gateway-peer-*`。这是本任务重点怀疑项。
  - Rune 固定版本 `fe9b5cf` 中 `wrap_anywhere` 仅改变无断点超长 token 的断行机会（`overflow_wrap`），仍优先在空格断行，且布局/shaping 有按 `wrap_anywhere` 区分的缓存 key；是否慢需实测。
- **PR #56（`0bc0a6f` / `d93f042`）**：`desktop/src/guide.rs` 与 `guide_dialog_view` 的文案/步骤顺序（4 步），以及 tests；**scripted 脚本不打开使用指南对话框**，故该改动不在 `perf-interaction-script.json` 路径上。
- PR #60 改 core traffic/engine gateway UI（`crates/proxybot-core/src/traffic.rs`、`gateway.rs`、`crates/proxybot-engine/...`）；PR #55/57/58 为 gates/CI/docs。`desktop/scripts/release-perf-gate.py`、`perf-interaction-script.json`、`window-perf-script.json` 与 7e74494 无 diff（D4 已核验，预算未改）。

## 3. 只读复跑实验（已发布工件，无本地构建）

方法：完全复用 `release-perf-gate.py` 的 headless scripted 调用（`--script desktop/scripts/perf-interaction-script.json --size 920x720 --scale 1 --theme light --at 3.0 --settle`）与环境（临时 profile、`PB2_BIND_LOOPBACK=1`、随机代理/透明端口、`PB2_SPIKE_HEARTBEAT_MS=0`、`PB2_BRIDGE_REFRESH_DELAY_MS=0`、`PB2_WORKER_EVENT_REFRESH_MS=10`），每个样本用新临时 profile 并按 gate 的 `seed_fixture` 写入同样 10,000 条 metadata SQLite 行。final 与基线二进制交替/同一脚本测量。原始日志与汇总：`/private/tmp/min82-probe/`（`summary.md`、`run-final10/`、`run-base10/`、`bisect/`、`vbench/`）。

### 3.1 完整脚本 10 次初测

| 二进制 | over-budget 轮数 | p95 中位（ms） | p99 中位（ms） | mean 中位（ms） |
| --- | --- | --- | --- | --- |
| final 5dc8389 | 7/10 | 1.66 | 8.50 | 0.447 |
| baseline 7e74494 | 9/10 | 1.93 | 8.94 | 0.496 |

### 3.2 逐事件截断定位（N=8，随后 N=20 复核）

把 `perf-interaction-script.json` 的事件按时间截断（`--at 3.0` 不变，帧数仍 181）：

| 变体 | final over / p99 中位 | baseline over / p99 中位 | 推论 |
| --- | --- | --- | --- |
| cut-1.60（至 1.55s nav-devices） | 0/8，3.464ms | 0/8，3.936ms | 导航前无超预算 |
| cut-1.70（同上） | 0/8，3.710ms | 0/8，3.647ms | 导航前无超预算 |
| cut-1.90（新增 1.75s `nav-gateway`） | 8/8，8.322ms | 6/8，8.721ms | **超预算帧来自首次 Gateway 导航帧** |
| cut-2.10（再加 1.95s `nav-setup`） | 7/8，8.62ms | 6/8，8.511ms | 仍是同类导航帧，两版相同 |

N=20 复核：

| 变体 | final over / p99 中位 / p95 中位 / mean 中位 | baseline over / p99 中位 / p95 中位 / mean 中位 |
| --- | --- | --- |
| cut-1.90（至 nav-gateway） | 11/20，8.415 / 1.668 / 0.368 | 19/20，8.636 / 1.744 / 0.403 |
| cut-3.00（完整脚本） | 16/20，8.595 / 1.844 / 0.483 | 16/20，8.482 / 1.781 / 0.468 |

- 两版二进制的 p95、p99、mean 中位数与超预算轮数**无可归因于 final 的差异**；基线甚至不低于 final。若 PR #59 正常文本 `wrap_anywhere` 明显拖慢 Gateway 首次布局，final 的 cut-1.90 应系统性高于基线（基线对 doctor check/overall 等仍用 `wrap()`），但实测相反/持平。
- 因此 PR #59/#56 不是该 scripted over-budget 的可证实根因；把 `wrap_anywhere` 改回 `wrap()` 不会消除该帧（基线即该对照，仍 16/20 ~ 19/20 超预算）。
- 超预算帧是**单帧墙钟离群**：Rune headless `frame/host.rs` 的 `ui_ms = (frame_start.elapsed() - decode_ms)`（墙钟），不是线程 CPU；基线/final 的典型 Gateway 导航帧约 8ms，单次 OS 抢占即可 >16.67ms。门禁日志只输出 `over budget N of 180` 与 p99（第二高的 ~8ms），不输出该离群帧的 index/单帧耗时，故无法仅凭现有日志给出精确帧号与 >16.67ms 的具体数值。

## 4. 因果置信度

- **高置信**：本场景 `scripted_over_budget_frames=1` 并非由 PR #59 的 `wrap_anywhere`（含正常 Gateway 文本）或 PR #56 的 guide 文案布局变化引入；基线 7e74494 二进制在同机同脚本下复现且分布持平/更高。
- **中置信**：超预算单帧是 `nav-gateway` 首次渲染帧的墙钟尾延迟（约 8ms 正常、偶发 >16.67ms），由调度抢占/噪声触发；尚缺逐帧 thread-CPU + 阶段 profile 才能排除该帧真实计算量偶发增大。
- **未证实**：具体超预算帧 index、单帧耗时、layout/shape/paint/update/encode 分量、thread CPU vs wall 差异，需要新 CI 工件的逐帧 profile。

## 5. 下一测量方案（需新 CI 工件 / 不改预算）

1. **逐帧 profile 工件**：在 CI-only trial workflow 构建 Desktop 工件时启用 Rune `frame-profile` feature（或等价的临时只读逐帧日志），用 `RUNE_FRAME_LOG=<file>` 运行 `perf-interaction-script.json`，输出每帧 `index/events/animating/update_ms/encode_ms/thread_cpu_ms` 与 `view/commit/layout/shape/paint` 阶段 CPU。对 final 5dc8389 与基线 7e74494 两个工件在同一 quiet 环境各跑 N≥10 次，锁定超预算帧 index 与阶段占比，并区分墙钟抢占 vs 真实 CPU。
2. **针对性测量**：若 profile 证实 `nav-gateway` 首帧真实 CPU 接近/超过 16.67ms，再针对 Gateway 首帧（两张 doctor 卡约 20 条检查 ~7k 文本 shaping/layout、首次页面构建）做最小优化；可评估 T11 分支已有的“重页面首帧先壳、下一帧完整页”思路（注意它只降低首反馈帧，不降低完整内容延迟），或核对正常文本 `wrap_anywhere` 的实际微基准成本。若 profile 显示离群帧 thread CPU 仍约 8ms，则应把该单帧失败归类为墙钟测时/调度噪声，讨论门禁口径（如用 thread CPU 或允许偶发单帧），但**改预算/口径须经监督批准，不能用于掩盖真实回归**。
3. **新 CI 复验**：任何修复或口径调整后，必须用**新 CI 产出的 Desktop 工件**重跑原预算、原脚本的完整 `release-perf-gate.py`（连续多轮，保留所有失败轮日志），并核验 `scripted_over_budget_frames=0` 稳定后才可更新 MIN-82 结论；在拿到新工件前 5dc8389 仍为间歇 FAIL。

## 6. 本轮修改与测试

- 源码改动：**无**（`git diff` 为空；未修改 `components.rs`/`dialogs.rs`/`guide.rs`/预算/脚本）。
- 提交/PR：**无**（证据不足，不盲改）。
- 本地验证：只读复跑已发布 CI 工件 headless 场景（上述 N=10/N=8/N=20），未跑本地 release build/package；未改动 D4 保留证据。
- 证据索引：`/private/tmp/min82-probe/summary.md`、`/private/tmp/min82-probe/vbench/`（N=20 原始 `*.log`）、`/private/tmp/min82-probe/run-final10/`、`/private/tmp/min82-probe/run-base10/`；D4 原始日志 `/private/tmp/proxybot-dsh-d4-5dc8389/out/perf/perf-run{1..4}/`（保留）。
