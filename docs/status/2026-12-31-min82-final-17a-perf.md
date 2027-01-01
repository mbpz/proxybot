# MIN-82 最终产品树性能与长稳复核

日期：2026-12-31。范围：main 17a5384 对应的最终产品代码（包含 PR #85 的
Gateway flow evidence typed UI 投影）；所有二进制均来自 GitHub Actions 只读
trial 工件，不在本地构建或打包 release。

## 结论

- Desktop 最终 UI 工件按原预算连续 4/4 轮 `release-perf-gate.py` PASS，未提高
  任何阈值；脚本帧 over-budget 每轮均为 0/180。
- arm64 Minimal 工件的 60 分钟墙钟 WireGuard soak PASS：29,442 轮，3,600,052 ms，
  资源、计数、有界 5000 行保留窗口与退出清理均通过。
- 真实窗口、10,000 行 fixture 的最终 UI 工件 60 分钟高负载 GUI soak 正在运行；
  完成结果将在本节更新。

## Desktop 工件与四轮原预算门禁

- PR #85 最终产品代码 head：`96425fd6be7361c614ef2c3771a5da726044bb56`；随后
  `adfd6938` 只增加报告，合并 main `17a5384` 的产品代码与该工件一致。
- Desktop trial run `52949659089` / artifact `18323756074`，digest
  `sha256:4b380f3322657b486426949ee9410cd8af677be4d551919fcd0855b22f9271aa`。
- 解包 binary `proxybot-desktop-trial-macos-arm64`：59,073,936 B，SHA-256
  `4a6bb0de1d887d802648ac3fb29d21dcea7d7489d80355cc1a978fc85e602259`；
  `.sha256` 校验 OK。

| 轮次 | 结果 | input p95/max ms | scripted p95 ms | over-budget | 初始/空闲 RSS | setup/first poll ms | 清理 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| run1 | PASS | 6.880 / 8.310 | 1.611 | 0 | 149.7 / 200.3 MiB | 79 / 130 | 端口释放/真实 engine |
| run2 | PASS | 7.080 / 10.525 | 1.735 | 0 | 150.3 / 200.8 MiB | 79 / 131 | 端口释放/真实 engine |
| run3 | PASS | 7.984 / 8.898 | 1.765 | 0 | 150.1 / 200.5 MiB | 95 / 139 | 端口释放/真实 engine |
| run4 | PASS | 6.962 / 11.586 | 1.481 | 0 | 150.2 / 200.6 MiB | 77 / 123 | 端口释放/真实 engine |

四轮同时通过：headless light first frame 41.7–44.4 ms ≤100；scroll frame
p95 ≤0.013 ms 且 over-budget=0；mounted rows=12 ≤64；idle total CPU
0.26–0.28 CPU-s ≤1.0；idle RSS ≤200.9 MiB ≤300；growth ≤+196608 B ≤8 MiB；
binary 59.1 MB ≤80 MiB。每轮完整 summary 在
`docs/status/evidence/min82/2026-12-31-final-17a/perf-run1..4/perf-summary.json`。

## 最终 arm64 Minimal 60 分钟 WireGuard 长稳

- 产品工件：main `6b66f95` trial run `52941920392` / artifact `18320403570`，tar
  digest `sha256:9bc4ba62e465a2a708774acb4ff17a00466ce4ac0e1560a4aefd3c267417c16d`；
  解包 binary SHA-256
  `ef35cb5463439f313e48b31ece55c3ef5b90169f802503eb0f99663966bc679c`。PR #79/#85
  后续提交只改测试、脚本、文档与 UI/Gateway typed projection；WireGuard daemon
  长稳产品路径相同，最终 UI 另由上面的四轮 gate 与 GUI soak 覆盖。
- 同一 live daemon/proxy 连续 `elapsed_ms=3600052`，完成 29,442 轮，
  `test result: 1 passed / 0 failed`。HTTP captured、TCP accepted、DNS queries、
  DNS relayed 均 29,442；active=0、dropped=0、failures=0。
- 最终 daemon RSS 5776 KiB、FD 15、threads 12；proxy RSS 10544 KiB、FD 25、
  threads 23；无持续增长，停止与 lease/端口清理通过。
- 原 60 分钟运行暴露的旧断言错误地把 5000 行保留窗口当成无限历史；修正后已由
  5200 轮实测和本次 60 分钟运行共同验证：数据库保留最近 5000 行连续窗口并逐 path
  校验，monotonic counters 证明全部轮次真实发生。原始日志在
  `docs/status/evidence/min82/2026-12-31-final-17a/r10b-wallclock-60m.log`。

## 最终 UI GUI 60 分钟

运行中：trial binary 4a6bb0de…，10,000 行 fixture，250 ms 输入周期，目标 3600 s。
完成后记录实际时长、frames/input samples、RSS/CPU/FD/threads 峰值与退出/端口清理。

## 边界

本报告固定机器/工件/负载，不泛化为其他硬件；没有本地 release build/package/tag/
publish，也没有放宽原预算。无障碍的人工键盘/IME/读屏证据属于 MIN-84/T13，不由本
报告替代。
