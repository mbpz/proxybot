# MIN-82 / T11 final evidence slot

- **State:** FINAL — MIN-82 Done（领队确认），证据已回填
- **Affects:** `mac-arm64-desktop-t11-soak` (PASS),
  `mac-arm64-lite-t11-r10b-long` (PASS)
- **Final commit:** `954b49dfbfd88ddb4ad2169730de4a955754d998`（Lite 工件
  精确 commit）；Desktop 高负载 GUI 工件为 `e6abdf2`（已包含 14ff55e 修复）。
- **Current status:** Done. 修复 14ff55e（PR #73 合并 main@954b49d）后用
  CI-only Minimal trial run 52927942138（artifact 18315236546，arm64 tar
  SHA-256 869b3982…，binary 4470d8bd…）验证：原 1,800 轮回归 PASS
  （214.6s，HTTP/TCP/DNS 各 1,800，active/dropped/failures 0）；单 daemon
  60 分钟墙钟 29,646 轮（测试末尾旧行数断言失败保留为历史，不伪写
  PASS）；5,200 轮保留窗口回归 PASS（621.57s，最新 5,000 条窗口逐 path
  校验）。Desktop e6abdf2 CI trial run 52931265972（binary b5e4ca31…）
  真实窗口高负载 GUI 60 分钟 PASS（14,398 事件/174,644 帧/11512 导航/
  120 资源样本无单调增长/正常清理与端口释放）。100k/40 连续真实请求与
  r10b 短/中等 soak 见 2026-12-31-min82-final-main-scale-soak.md。

## Final evidence

- docs/status/2026-12-31-min82-fixed-artifact-soak.md
- docs/status/evidence/min82/2026-12-31-fixed-artifact-soak/r10b-1800-pass.txt
- docs/status/evidence/min82/2026-12-31-fixed-artifact-soak/r10b-wallclock-60m-v2.txt
- docs/status/evidence/min82/2026-12-31-fixed-artifact-soak/r10b-5200-v2.txt
- docs/status/evidence/min82/2026-12-31-fixed-artifact-soak/gui-60m/summary.json
- docs/status/2026-12-31-min82-final-main-scale-soak.md
- docs/status/evidence/min82/2026-12-31-final-main-80426e7/traffic-bench.json
- docs/status/evidence/min82/2026-12-31-final-main-80426e7/r10b-soak.txt
- https://github.com/mbpz/proxybot/actions/runs/52927942138
- https://github.com/mbpz/proxybot/actions/runs/52931265972

## Remaining boundaries (preserved)

- 修复前 80426e7 的 1,800 轮 FAIL、Preview.5 FAIL 与 main@5dc8389 2/4
  间歇 FAIL 历史保留；60 分钟墙钟日志中的唯一 FAIL 已明确归类为旧行数
  假设，不伪写成 PASS，正确保留窗口断言由 5,200 轮 PASS 直接验证。
- 联合并发（HTTPS/WSS/TLS/多 capture/Gateway）未单独成表，不据此宣称
  未取证的组合结果；不替代 T13 人工无障碍/物理键盘/读屏（监督
  2026-12-31 20:12 指示属当前验收范围外），也不代表其他平台或最终候选。
- 证据均为 CI-only 工件只读验证，无本地 release build/package；raw 日志
  已归档到上述 evidence 目录。
