# MIN-82 修复后 CI 工件长稳验证（2026-12-31）

结论：**WireGuard 握手限流修复已由精确提交的 CI 新工件验证；原 1,800 轮回归、
单 daemon 60 分钟墙钟负载、超过 SQLite 保留窗口的 5,200 轮回归，以及真实窗口
高负载 GUI 60 分钟均取得通过证据。** 旧 `main@80426e7` 工件只保留为故障复现，
不再用于声称修复生效。

## 工件来源与身份

- 修复提交：`14ff55e`，合并提交/origin main：`954b49dfbfd88ddb4ad2169730de4a955754d998`。
- 该 commit 的 Minimal CLI CI run `52927268565`：macOS、Windows、供应链均 success。
- 精确 SHA 的 CI-only Minimal trial build run `52927942138`：success，head
  `954b49d…`，工作流为 `minimal-trial-build.yml`，没有 tag、Release 或本地构建。
- arm64 artifact `trial-minimal-arm64`（id `18315236546`）；下载 tar
  `proxybot-min-aarch64-apple-darwin.tar.gz` SHA-256
  `869b3982e9c3997c03cd03ac790699260bff408770169fa5d03d1d7ec5d258b3`，
  与随包 `.sha256` 一致。
- 解包 `proxybot --version` = `proxybot 2.2.0`，Mach-O arm64，二进制 SHA-256
  `4470d8bd9861f7f9afd3b6cf7e1088b72dbb21b86718fb6f6cbf192146f3ced8`。

## 原 1,800 轮回归

使用上述新工件、原 60 ms 间隔、原 timeout / budget / round 数，debug 测试驱动只
作为进程控制器，实际 proxy 与 detached WireGuard daemon 是 CI arm64 工件。

- 完成 `1,800` 轮，耗时 `214,552 ms`（约 214.6 秒）。
- daemon counters：HTTP captured 1,800、TCP accepted 1,800、active 0、dropped 0、
  DNS queries/relayed 1,800、failures 0。
- 最终 daemon RSS 5,728 KiB、FD 15、线程 12；proxy RSS 9,200 KiB、FD 25、线程 23。
- 旧版默认 `Store.list()` 只返回前 200 行，首次运行末尾因此误报；改为 keyset
  分页读取完整本地保留窗口后复跑 PASS。该分页修正和测试结果见
  [`r10b-1800-pass.log`](evidence/min82/2026-12-31-fixed-artifact-soak/r10b-1800-pass.txt)。

## 单 daemon 60 分钟墙钟负载

以 `R10B_SOAK_DURATION_MS=3600000` 让同一 live daemon/proxy 持续运行；没有通过
放大 timeout、降低断言或用多个短进程拼接一小时。

- 完成 `29,646` 轮，`elapsed_ms=3600044`（**36,000,044 ms，恰满 60 分钟**）。
- daemon counters：HTTP captured 29,646、TCP accepted 29,646、active 0、dropped 0、
  DNS queries/relayed 29,646、failures 0。
- daemon 最终 RSS 5,744 KiB、FD 16、线程 12；proxy RSS 10,464 KiB、FD 25、线程 23。
  全程资源与 FD/线程保持在原断言上限内，进程与 daemon 正常停止。
- **测试末尾的旧断言返回 FAIL**：它要求 29,646 条历史仍全部存在，但 SQLite
  按产品设计只保留最新 `MAX_ROWS=5,000` 行。实际查询得到恰好 5,000 行；daemon 的
  单调 counters 已证明 29,646 轮均实际观测。完整日志保留为
  [`r10b-wallclock-60m-v2.log`](evidence/min82/2026-12-31-fixed-artifact-soak/r10b-wallclock-60m-v2.txt)，
  不把这条旧断言伪写成 PASS。
- 测试已改为验证：保留行数恰为 `min(completed_rounds, MAX_ROWS)`，内容恰为最新
  有界窗口，且窗口内每条身份都是 gateway / wireguard_peer / confirmed。随后用
  **5,200 轮**（故意超过 5,000）在新 CI 工件上复跑：`621.57 s` PASS，HTTP/TCP/DNS
  各 5,200，active/dropped/failures 0，最终保留并逐 path 校验最新 5,000 条；
  日志见 [`r10b-5200-v2.log`](evidence/min82/2026-12-31-fixed-artifact-soak/r10b-5200-v2.txt)。

## 高负载真实窗口 GUI 60 分钟

Desktop 工件来自另一个 CI-only trial run `52931265972`（success），精确 commit
`e6abdf235b49e3dcf73e5dc9ed034c32acc6f41b`（已包含 WireGuard 修复）；artifact
`desktop-trial-macos-arm64`，binary SHA-256
`b5e4ca311ab549c7d9e56db80b55255df5273d2c3b3c1dbc07c58cfc2e18ef21`，
manifest 的 version `0.0.2`、commit、SHA 与下载文件一致。

测试在 10,000 条 metadata fixture 上以 250 ms 间隔持续输入——每周期轮换
theme-toggle、Traffic、Devices、Gateway、Setup 导航，尾段执行 refresh/cancel、
危险清理确认取消、回 Traffic、quit。临时 HOME/TMPDIR/profile/随机 loopback 端口
均隔离，profile/CA 不入证据。

- 目标/实际墙钟：`3,600` / `3,600.468 s`；脚本事件 14,398；return code 0。
- status：`backend=proxybot-engine`，共 174,644 帧；受采样器保存 512 个
  input→frame 样本；累计 11,512 次导航；`crash_redacted=false`、无 backend error。
- 120 个资源样本：RSS 峰值 243,936 KiB（启动/首批高频输入），末值 147,328 KiB；
  CPU 5.1–18.1%；线程 22–27（末 22）；FD 61–67（末 62）。没有单调增长趋势。
- 正常清理：`phase=stopped`、`tasks_stopped=true`、`bridge_closed=true`、
  `bridge_running=false`、`bridge_joined=true`、`quit_cleanup_count=1`，最后事件
  `quit cleanup complete`；随机端口已释放，无残留 GUI/daemon。
- 原始结构化证据：
  [`gui-60m/summary.json`](evidence/min82/2026-12-31-fixed-artifact-soak/gui-60m/summary.json)、
  [`resources.jsonl`](evidence/min82/2026-12-31-fixed-artifact-soak/gui-60m/resources.jsonl)、
  [`status.json`](evidence/min82/2026-12-31-fixed-artifact-soak/gui-60m/status.json)、
  `gui.log`（该日志未归档到本目录）。

## 证据边界

- 时长/资源断言使用上面的 CI 工件；没有本地 release build/package，没有改性能
  预算，也没有用已淘汰的旧二进制证明修复。
- GUI 断言验证真实窗口、持续输入、资源稳定和退出/端口清理；本轮不重跑或改写
  T11 的每帧预算阈值，也不把高负载长稳等同于无障碍或物理 OS 键盘/读屏验收。
- WireGuard 60 分钟日志中的唯一 FAIL 已明确归类为旧历史行数假设；正确的保留窗口
  断言由 5,200 轮 PASS 直接验证。
