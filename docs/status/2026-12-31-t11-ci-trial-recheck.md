# T11 / MIN-82 — CI-only Desktop trial 工件与 input→frame 预算复验（2026-12-31）

结论：**新的 CI-only Desktop trial arm64 GUI 工件（commit `30d41d6`，GUI SHA-256 `af183c4c…bcff02`，run 52883689819 success）在未改预算/脚本/样本的前提下通过原 `release-perf-gate.py` 连续两轮完整 run 与 4 次聚焦真实窗口 `--window-script`。** 该工件包含已审阅的 T11 修复 `012a3a3`（仅父提交多一个新 workflow 文件）。Preview.5 旧工件 R3 的 FAIL 证据保持不变。

边界：本次只验证 T11 的 input→frame 预算及门禁内其它预算/清理；**完整内容就绪延迟尚未单独测量**（R4 设计预期约为首反馈后一帧，未降低、未在本轮测得）；100k/背压/并发/r10b soak（UNEXECUTED_POLICY）/小时级长稳等仍未覆盖。因此 **MIN-82 保持 In Progress，不宣称全部 T11 完成**。

## 1. 新增 CI-only workflow 与 PR 触发

- 文件：`.github/workflows/desktop-trial-build.yml`（commit `30d41d67482df51822a21e8ea70f15ce841fc431`，父提交 `012a3a3`，仅新增该 workflow；未改源码/版本、未创建 tag/release、无 publish/signing secrets）。
- 触发：`pull_request`（paths `desktop/**`、`.github/workflows/desktop-trial-build.yml`）+ `workflow_dispatch`；`permissions: contents: read`；GitHub 托管 `macos-latest` runner 上 `rustup target add aarch64-apple-darwin`、`cargo fetch --locked`、`python3 -I desktop/scripts/check_rune_pin.py --no-source`、`cargo build --release --locked --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml`；校验 Mach-O arm64；计算 SHA-256 + 写 `trial-manifest.json`（commit/run/pr_head_sha/github_sha/version/kind）；`actions/upload-artifact@v7` 上传 `desktop-trial-macos-arm64`（retention 7 天，仅 GUI 二进制 + .sha256 + manifest，无 App/tarball/release/签名）。
- 触发结果：PR #50 的 synchronize 触发 run **52883689819**（event=pull_request，headBranch=`fix/min82-input-latency`，headSha=`30d41d67482df51822a21e8ea70f15ce841fc431`）→ **success**（job `Build Desktop arm64 trial GUI binary (no publish)` 9m28s）。
- 同时触发的 `Desktop release contract tests`（push run 52883682739、pull_request run 52883689746）均 **success**（仅 fake tools contract，不产 release GUI）。
- 未创建 tag/release；`gh release list` 最新仍为既有 `desktop-v0.0.1-preview.5`（Pre-release），无新 Release。

## 2. Artifact 只读核验（下载到 `/private/tmp/proxybot-r6-t11-ci-2026-12-31/`）

- Artifact：`desktop-trial-macos-arm64`，id `18296479412`，24,711,962 B，GitHub artifact digest `sha256:89ad580d9454f8d93813a831d49f21381d6e7c5798829465f9c1e46442ced6ec`，`expired=false`；`gh run download 52883689819` 成功。
- 二进制：`proxybot-desktop-trial-macos-arm64`，**58,972,512 B**，SHA-256 **`af183c4c4915f5edaa61d7014822e02ec982305f39282ee8203790ac0fbcff02`**；`file` = `Mach-O 64-bit executable arm64`；与同包 `.sha256` 校验一致。
- `trial-manifest.json`：`kind=desktop-trial-ci-only`、`commit=30d41d67482df51822a21e8ea70f15ce841fc431`（== run headSha）、`pr_head_sha=30d41d6…`、`github_sha=ec93fc417791eba46be7c239497189ba76194c6b`（PR merge commit，记录用）、`event=pull_request`、`run_id=52883689819`、`desktop_version=0.0.1`、note 明示非 Preview/stable、无 publish/signing。
- 源码关系：`012a3a326d62f14e32936069fb2adece319055da` 是 `30d41d67482df51822a21e8ea70f15ce841fc431` 的父提交，`git diff 012a3a3..30d41d6` 仅 `.github/workflows/desktop-trial-build.yml`（+148）；即该 GUI 二进制由包含已审阅修复 `012a3a3` 与 CI workflow 的 `30d41d6` 构建，不是 Preview.5 旧二进制。

## 3. 复验环境与命令

- 机器：Mac16,10（Apple M4，10 核），16 GiB，macOS 27.3.1（26C91），AC 电源；DELL U2723QE UI 1920×1080 @60Hz；loadavg run1 `2.77→3.23`、run2 `3.38→3.13`（3.55 基线）、聚焦后 `3.12`；无其他 ProxyBot/手机自动化进程。
- 命令（`PB2_CA_PORT=0` 隔离 CA 端口；脚本自身用临时 profile + `free_port()` 随机 loopback 代理/透明端口）：
  ```bash
  EV=/private/tmp/proxybot-r6-t11-ci-2026-12-31
  BIN="$EV/artifact-download/proxybot-desktop-trial-macos-arm64"
  env PB2_CA_PORT=0 python3 -I desktop/scripts/release-perf-gate.py "$BIN" "$EV/out/perf-run1"  # exit 0, MIN34_RELEASE_PERF_GATE_PASS
  env PB2_CA_PORT=0 python3 -I desktop/scripts/release-perf-gate.py "$BIN" "$EV/out/perf-run2"  # exit 0, MIN34_RELEASE_PERF_GATE_PASS
  env PB2_CA_PORT=0 python3 -I "$EV/scripts/focused-window.py" "$BIN" "$EV/evidence/focused"      # 4 × 真实窗口 --window-script, rc 0
  ```
- 未改 `BUDGETS`、`release-perf-gate.py`、`window-perf-script.json`、`perf-interaction-script.json` 或样本数/阈值；窗口脚本仍 25 个输入样本。

## 4. 两轮完整门禁预算表（新 CI GUI；原预算，未放宽）

| 预算项 | 预算 | run1 | run2 | 结果 |
| --- | --- | --- | --- | --- |
| `input_p95_ms`（真实窗口 25 样本） | ≤16.67 | **9.740** | **8.252** | PASS |
| `input_max_ms` | ≤33.34 | **12.964** | **9.656** | PASS |
| `scripted_over_budget_frames` | =0 | **0** | **0** | PASS |
| `scripted_frame_p95_ms` | ≤16.67 | 1.699 | 1.602 | PASS |
| `scroll_frame_p95_ms` | ≤16.67 | 1.699 | 1.318 | PASS |
| `scroll_over_budget_frames` | =0 | 0 | 0 | PASS |
| `scroll_mounted_rows` | ≤64 | 10 | 10 | PASS |
| `setup_ms_max` | ≤500 | 104 | 96 | PASS |
| `first_poll_ms_max` | ≤1000 | 215 | 203 | PASS |
| `idle_marginal_cpu_s` | ≤0.10 | -0.04 | 0.0 | PASS |
| `idle_total_cpu_s_16` | ≤1.0 | 0.24 | 0.28 | PASS |
| `idle_rss_bytes_16` | ≤314,572,800 | 196,378,624 | 202,129,408 | PASS |
| `idle_rss_growth_bytes` | ≤8,388,608 | -5,767,168 | 163,840 | PASS |
| `headless_light_first_frame_ms` | ≤100 | 41.2 | 40.37 | PASS |
| `scripted_rss_bytes` / `scroll_rss_bytes` | ≤268,435,456 | 150,077,440 / 141,869,056 | 149,979,136 / 141,869,056 | PASS |
| `binary_bytes` | ≤83,886,080 | 58,972,512 | 58,972,512 | PASS |
| `input_samples` | ≥10 | 25 | 25 | PASS |
| 其余 gate 断言（`idle_heartbeat_ms=0`、`idle_heartbeat_events≤2`、`idle_produced≤3`、`idle_backend_real`、`window_perf_backend_real`、`idle_cleanup_joined`、`window_perf_cleanup`、`idle_listener_ports_freed`、`window_perf_listener_ports_freed`） | — | 全部 PASS | 全部 PASS | PASS |

`perf-summary.json` 两轮 `failures=[]`；证据：`out/perf-run1/perf-summary.json`、`out/perf-run2/perf-summary.json` 及各自原始 RSS/CPU/frame/time 日志；stdout/exit：`evidence/perf-run1-stdout.txt`（exit 0）、`evidence/perf-run2-stdout.txt`（exit 0）。

## 5. 4 次聚焦真实窗口 `--window-script`（同一 CI GUI）

| 聚焦 run | samples | p50 ms | p95 ms（≤16.67） | max ms（≤33.34） | frames | rc | phase / cleanup | ports freed |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 25 | 1.668 | **9.316** | **10.811** | 134 | 0 | stopped / quit_cleanup_count=1, quit cleanup complete | true |
| 2 | 25 | 1.776 | **9.995** | **19.025** | 134 | 0 | 同上 | true |
| 3 | 25 | 2.002 | **9.238** | **17.098** | 135 | 0 | 同上 | true |
| 4 | 25 | 1.510 | **7.751** | **10.267** | 134 | 0 | 同上 | true |

全部 `backend=proxybot-engine`、`navigate_count=4`、`bridge_joined=true`、`tasks_stopped=true`、`bridge_closed=true`；无 CI GUI 残留进程。证据：`evidence/focused/focused-summary.json`、`evidence/focused/window-*.log/status.json`、`evidence/focused-stdout.txt`。

## 6. 与旧 Preview.5 FAIL 对比

| 指标 | Preview.5 旧工件（R3，保持 FAIL） | 新 CI trial 工件（`30d41d6` / GUI `af183c4c…`） |
| --- | --- | --- |
| 门禁 `input_p95_ms` run1/run2 | 18.699 / 18.362 FAIL | **9.740 / 8.252 PASS** |
| 门禁 `input_max_ms` run1/run2 | 18.781 / 30.132 PASS | **12.964 / 9.656 PASS** |
| 门禁 `scripted_over_budget_frames` | 1 / 0（间歇 FAIL） | **0 / 0 PASS** |
| 聚焦 4 次 `input_p95_ms` | 17.260–20.141（6/6 失败） | **7.751–9.995（4/4 PASS）** |
| 聚焦 max | 最高 37.423（3/4 超） | 最高 19.025（4/4 ≤33.34） |
| 其它门禁预算/清理 | 主要 PASS（除上述失败） | 全部 PASS |

## 7. 保留边界（不宣称全部 T11 完成）

- **完整内容就绪延迟未单独测**：本轮输入样本度量的是首个编码帧（新的真实页壳：标题+面用户摘要；Traffic/Devices 同帧完整）。R4 已说明完整 Gateway/Setup 页面体在下一帧自动构建，完整内容总延迟预计约多一帧、未降低；本轮未添加该测量，不声称其达标或改善。
- **仍未覆盖**（按 R3/R4 报告）：100k SQLite history 过滤/分页/详情/虚拟滚动/缓存有界、真实窗口 10k、连续真实 proxy 事件/背压/高频突发/慢消费者/并发 HTTP/HTTPS/WSS/TLS/multi-capture/大 body、真实 capture 与 Gateway/WireGuard 互斥、r10b detached daemon/TLS MITM/slow-sink soak（`UNEXECUTED_POLICY`，本地 release 构建被禁、无等价 CI 工件入口）、小时级/高负载长稳（UNEXECUTED）。
- 结论限定：本报告证明 T11 的 **Preview.5 修复候选在 CI-only trial arm64 GUI 工件上通过原 input→frame 预算与门禁其它预算/清理**；不等于 MIN-82 全部要求完成，MIN-82 保持 In Progress。

## 8. 证据与 MANIFEST

- 目录：`/private/tmp/proxybot-r6-t11-ci-2026-12-31/`
  - `run-meta.json`、`artifacts.json`、`run-watch.log`；`artifact-download/`（GUI 二进制、`.sha256`、`trial-manifest.json`）
  - `evidence/`（run1/run2 stdout/exit/context、run1-monitor、focused/ 4 次日志与状态、binary sha/file、focused-stdout）
  - `out/perf-run1/`、`out/perf-run2/`（perf-summary.json 与全部原始日志）
  - `scripts/focused-window.py`
  - `MANIFEST.sha256`（覆盖上述所有文件并校验通过）
- 旧证据保持不动：R3 FAIL 证据 `/private/tmp/proxybot-r3-t11-2026-12-31/` 与 `docs/status/2026-12-31-t11-preview5-perf.md` 未修改。
