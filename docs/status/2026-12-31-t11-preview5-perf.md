# T11 / MIN-82 — Preview.5 已发布 CI 工件主机性能门禁（2026-12-31）

结论：**Preview.5 CI 工件 `release-perf-gate` FAIL（不可放宽预算）。**
两次完整门禁均退出码 1：`input→frame p95` 两次均超 16.67ms 预算（18.699 / 18.362ms）；首轮另有 `scripted_over_budget_frames=1`（预算 0）。最小聚焦复现中真实窗口 `--window-script` 再跑 4 次，`input_p95` 4/4 超预算（共 6/6 次失败），且 3/4 次 `input_max` 超 33.34ms。其余预算项全部通过。未修改任何预算、未改源码、未本地构建/打包，未碰手机/网络/Gateway。
本轮只做 MIN-82 / FULLTEST-T11 的 Preview.5 主机性能门禁；R1/R2/T08 证据未改动。证据位于 `/private/tmp/proxybot-r3-t11-2026-12-31/`（`evidence/`、`out/`、`artifact/`；`MANIFEST.sha256` 覆盖 530 个文件并校验通过）。

## 1. 机器、环境与工件

| 项 | 实测值 |
| --- | --- |
| 机器 | Mac16,10（Apple M4，10 核），16 GiB RAM（17,179,869,184 B） |
| macOS | 27.3.1（build 26C91） |
| 电源 | AC Power（接电源） |
| 后台负载 | 采集时 loadavg `3.09 3.52 3.55`；run1 监控期间约 `2.89→2.98`，run2 前后 `2.90→3.41 3.45 3.51`；主机有其他后台任务（含 CUA node），无 ProxyBot/手机自动化进程；`top` 在本沙箱不可用（Operation not permitted），未取得进程级 CPU 排名；8088/8089/8090 空闲 |
| 时间/地点 | 2026-12-31 09:33–09:38 CST，macOS arm64，隔离临时目录 `/private/tmp/proxybot-r3-t11-2026-12-31` |
| 工件 | 已发布 Preview.5：`proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`，SHA-256 `c2e35bcd0a5453257c7cdbadaba2b1d5a01c036d90342fe5e145be526b8ee5bf` |
| GUI 二进制 | `ProxyBot.app/Contents/MacOS/ProxyBot`，SHA-256 `2924872b431d5a78c4dabe86239bee82d60b92dd03d62db72ec8902b4a0bfae5`，58,654,640 B，Mach-O arm64；sidecar `proxybot 2.2.0` |
| 版本/commit | tag `desktop-v0.0.1-preview.5`，commit `acb8f2b96a0e810fa87b9a4e2ca436659cbb4fc3`（与本地 `main` 一致）；CI run `52531408645` success；ADHOC 未签名预览（未公证） |

工件哈希/来源证据：`evidence/tar.sha256`、`evidence/gui-binary.sha256`、`evidence/gui-binary-size.txt`、`evidence/release-status.txt`、`evidence/repo-head.txt`、`evidence/machine-baseline.txt`、`evidence/background-load-top.txt`。

## 2. 脚本范围确认（只消费外部 CI 二进制）

- `desktop/scripts/release-perf-gate.py <release-binary> <out-dir>`：**不执行任何 cargo/build/package**，只对传入的外部二进制启动真实 Rune headless/真实 macOS 窗口测量，使用临时 profile（`tempfile.TemporaryDirectory`）、`free_port()` 随机 loopback 代理/透明端口、`PB2_BIND_LOOPBACK=1`，并写 `perf-summary.json` 与原始日志。`--help` 不被脚本支持（缺参数直接 IndexError），不是门禁缺陷。
- 覆盖内容：10,000 行 SQLite fixture（脚本自带 `fixture_rows=10000`，**非 100k**）用于 headless light/scripted/scroll；5 次真实窗口冷启（auto-exit 1.5s）；8s/16s 真实窗口 idle（CPU/RSS/事件/清理）；真实窗口 `--window-script` 输入→frame 延迟（25 样本）与退出清理/端口释放。
- 端口隔离：脚本自行分配代理/透明端口；未设置 CA 端口，默认会绑 `192.168.3.207:8090`。本轮显式导出 `PB2_CA_PORT=0` 禁止 CA 监听，避免非隔离/正式端口；监控确认只有 `127.0.0.1` 随机高位端口（65067/65068、65078/65079、65087/65088、65093/65094、65110/65111、65117/65118、65138/65139、65178/65179），无 8090 监听（`evidence/run-monitor.txt`）。
- 采集到门禁脚本 PID 32713 及其子进程 PID 32871、32905、32947、32989、33048、33091/33092、33266/33267、33655；运行结束后均退出（`pgrep` 无残留、`lsof` 无 ProxyBot 监听、8088/8089/8090 空闲）。
- 其他脚本判定：`minimal/r10b-daemon-soak.sh` 内含 `cargo build --release` 与 `cargo test --release ... r10b_`，按 CI-only 政策**禁止运行**，标 `UNEXECUTED_POLICY`；`desktop/scripts/d4-traffic-gate.sh` 只消费外部 binary，但其 fixture 仅 40 行、覆盖过滤/HAR/窄窗功能，不是 100k 或背压性能入口，本轮未作为 T11 性能证据。

## 3. 执行命令与退出码

```bash
# run1（完整门禁）
env PB2_CA_PORT=0 python3 -I desktop/scripts/release-perf-gate.py \
  /private/tmp/proxybot-r3-t11-2026-12-31/artifact/extracted/ProxyBot.app/Contents/MacOS/ProxyBot \
  /private/tmp/proxybot-r3-t11-2026-12-31/out/release-perf
# exit=1  -> PERF GATE FAILED: scripted_over_budget_frames: actual=1 budget=0; input_p95_ms: actual=18.699 budget=16.67

# run2（最小复现，同一 CI 二进制/同一门禁）
env PB2_CA_PORT=0 python3 -I desktop/scripts/release-perf-gate.py \
  .../ProxyBot /private/tmp/proxybot-r3-t11-2026-12-31/out/release-perf-run2
# exit=1  -> PERF GATE FAILED: input_p95_ms: actual=18.362 budget=16.67

# 聚焦最小复现（同一 CI 二进制、同一仓库 `--window-script`/`perf-interaction-script.json`，各自新临时 profile/随机 loopback 端口）
env PB2_CA_PORT=0 python3 -I /private/tmp/proxybot-r3-t11-2026-12-31/evidence/focused-repro.py \
  .../ProxyBot /private/tmp/proxybot-r3-t11-2026-12-31/evidence/focused-repro
# harness exit=0；真实窗口 --window-script x4 + headless scripted x3，见下文
```

原始输出：`evidence/release-perf-stdout.txt`、`evidence/release-perf-exit.txt`（1）、`evidence/release-perf-run2-stdout.txt`、`evidence/release-perf-run2-exit.txt`（1）、`evidence/focused-repro-stdout.txt`、`evidence/focused-repro/focused-summary.json` 及 `out/release-perf*/` 下 `perf-summary.json`、`headless-light.log`、`scripted-interaction.log`、`scroll-bench.log`、`real-window/cold-*.log/json`、`real-window/idle-*-time.log/status.json`、`real-window/window-perf.log`、`real-window/status-window-perf.json`。

## 4. 不可放宽预算表（实际值 vs 预算）

| 预算项（BUDGETS） | 预算 | run1 | run2 | 结论 |
| --- | --- | --- | --- | --- |
| `input_p95_ms`（真实窗口 25 样本） | ≤ 16.67 | **18.699 FAIL** | **18.362 FAIL** | **FAIL（6/6 次复现超预算）** |
| `input_max_ms` | ≤ 33.34 | 18.781 PASS | 30.132 PASS | PASS（run1/2），聚焦复现 3/4 超预算（见下） |
| `scripted_over_budget_frames` | = 0 | **1 FAIL** | 0 PASS | 间歇 FAIL（首轮 1 帧；后续 4 次为 0） |
| `scripted_frame_p95_ms` | ≤ 16.67 | 2.314 PASS | 1.798 PASS | PASS |
| `scroll_frame_p95_ms` | ≤ 16.67 | 1.487 PASS | 1.287 PASS | PASS |
| `scroll_over_budget_frames` | = 0 | 0 PASS | 0 PASS | PASS |
| `scroll_mounted_rows` | ≤ 64 | 10 PASS | 10 PASS | PASS |
| `setup_ms_max`（5 次冷启最大） | ≤ 500 | 114 PASS | 115 PASS | PASS |
| `first_poll_ms_max`（5 次冷启最大） | ≤ 1000 | 199 PASS | 202 PASS | PASS |
| `idle_marginal_cpu_s`（8→16s） | ≤ 0.10 | 0.01 PASS | 0.0 PASS | PASS |
| `idle_total_cpu_s_16` | ≤ 1.0 | 0.29 PASS | 0.30 PASS | PASS |
| `idle_rss_bytes_16` | ≤ 300 MiB（314,572,800） | 203,145,216 PASS | 203,292,672 PASS | PASS |
| `idle_rss_growth_bytes`（8→16s） | ≤ 8 MiB（8,388,608） | 262,144 PASS | -376,832 PASS | PASS |
| `headless_light_first_frame_ms` | ≤ 100 | 40.9 PASS | 42.89 PASS | PASS |
| `headless_rss`：scripted / scroll | ≤ 256 MiB（268,435,456） | 154,681,344 / 145,915,904 PASS | 154,615,808 / 145,752,064 PASS | PASS |
| `binary_bytes` | ≤ 80 MiB（83,886,080） | 58,654,640 PASS | 58,654,640 PASS | PASS |
| 其余 gate 断言：`idle_backend_real`、`window_perf_backend_real`、`idle_cleanup_joined`、`window_perf_cleanup`、`idle_listener_ports_freed`、`window_perf_listener_ports_freed`、`input_samples>=10`、`idle_heartbeat_ms=0`、`idle_heartbeat_events<=2`、`idle_produced<=3` | — | 全部 PASS | 全部 PASS | PASS |

**失败项明细：**
1. `input_p95_ms`：预算 16.67ms；run1=18.699、run2=18.362；聚焦复现 4 次=20.141 / 17.993 / 17.260 / 18.262（4/4 超预算，全部 6 次均失败）。同批 `input_max_ms` 聚焦复现为 29.471 / **34.761** / **37.423** / **33.898**（3/4 超 33.34ms）。
2. `scripted_over_budget_frames`：run1=1（预算 0）；run2=0；聚焦复现 3 次=0/0/0。该失败为间歇性，但首轮真实门禁失败必须保留。
3. 未修改任何预算；未更改源码。

## 5. 覆盖核对与未执行项（不可用短跑冒充）

| MIN-82 要求 | 本轮结论 | 说明 |
| --- | --- | --- |
| Preview.5 已发布 CI 工件 `release-perf-gate`（setup/first poll/idle CPU/RSS/帧/输入延迟/headless RSS/binary/清理） | **FAIL** | 见预算表；run1/run2 均 exit 1 |
| 10k 真实窗口 fixture 加载与滚动稳定 | **部分覆盖/PARTIAL** | 门禁只做 headless 10k fixture light/scripted/scroll；真实窗口 10k fixture 未执行 |
| 100k SQLite history 过滤/分页/详情/虚拟滚动/缓存清空后 RSS/句柄/挂载行有界 | **UNEXECUTED** | `release-perf-gate.py` 仅 seed 10,000 行；100k 场景对应仓库测试需 `cargo test`（且非发布二进制性能入口）；本轮未改跑、不冒充 |
| 连续真实 proxy 事件不丢 total/去重、queue 有界、溢出/背压计数真实 | **UNEXECUTED** | 无消费外部 CI 二进制的等价入口在本轮运行；未用 mock/短跑替代 |
| 高频事件突发/慢消费者/慢 sink/并发 HTTP/HTTPS/WSS/TLS/multi-capture/大 body 队列内存有界 | **UNEXECUTED** | 同上 |
| 真实 capture 与 Gateway/WireGuard 同时运行互斥/并行 | **UNEXECUTED** | 本轮明确不做 Gateway/T06/T07，不操作网络 |
| r10b detached daemon / TLS MITM / slow-sink soak（默认约 16/12/3 轮） | **UNEXECUTED_POLICY** | `minimal/r10b-daemon-soak.sh` 与 `cargo test --release ... r10b_` 均本地 release 构建/测试，违反 CI-only 政策；无只消费 CI 工件的等价入口 |
| 小时级/高负载长稳 | **UNEXECUTED** | 仅执行门禁内 8s/16s idle、5 次冷启、真实窗口 scripted 3s 与聚焦短探针；不声称生产长稳 |

## 6. 恢复与清理

- 门禁的临时 profile（`tempfile.TemporaryDirectory`）随进程退出自动清理；未写正式用户 profile/Applications/CA；未触及 R1/R2/T08 证据。
- 运行结束后无 `ProxyBot`（R3 解包二进制）进程、无 ProxyBot 监听端口、8088/8089/8090 空闲；`evidence/run-monitor.txt` 记录运行中 PID/端口。
- 未修改任何源码（仅新增本报告）；`git status` 中 R1/R2/T08 报告保持未跟踪原状。
- 证据脱敏：仅合成 fixture/公开脚本测量数据，无真实用户流量、无 key/cookie/PIN；`MANIFEST.sha256` 覆盖 530 文件校验通过。

## 7. 下一个最小修复/复验包建议（等待监督派发）

1. **修复范围（最小）**：真实窗口 `--window-script` 输入→编码帧延迟路径（`PB2_BRIDGE_REFRESH_DELAY_MS=250`、`PB2_WORKER_EVENT_REFRESH_MS=10`、25 样本，预算 p95≤16.67ms、max≤33.34ms）。Preview.5 在 6/6 实测中 p95 18.36–20.14ms，max 间歇 33.90–37.42ms；先最小定位输入事件到下一次编码帧的调度/刷新/合成链路，不通过调高预算解决。修复后须 CI 重新产出 Preview 工件再复验。
2. **复验包**：同一 `release-perf-gate.py`（预览/最终 CI GUI 二进制，隔离 `PB2_CA_PORT=0`、隔离 profile/端口）+ 4 次聚焦 `--window-script`，同时确认 `scripted_over_budget_frames` 连续多次为 0（当前 1/5 次为 1）。
3. **尚未覆盖的 MIN-82 大项需另排**：100k 历史规模/背压/并发与 r10b soak 需能消费 CI 工件的等价入口或另行裁决；小时级长稳需单独时段；在此之前 MIN-82 保持 In Progress，不移动状态。
