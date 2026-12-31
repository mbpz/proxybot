# MIN-77 / T06 final evidence slot

- **State:** OPEN — awaiting final physical evidence
- **Affects:** `mac-arm64-gateway-root-ci` (FAIL，当前承诺·阻塞发布，待修复/
  复跑), `mac-arm64-gateway-physical` (BLOCKED), `xiaomi9-gateway`
  (BLOCKED), `xiaomi9-t15` (BLOCKED)
- **Current status:** PR #75 (701c4f5) 修复 PF 启停/健康证明与 handoff
  data-dir 绑定，PR #80 (850eba2) 修复 e6abdf2 的 pfctl -E stderr token
  解析与心跳清理（run 52936754088 PASS=204 FAIL=0）。前序等价代码
  `fe703ae`（PR #87 功能 HEAD）root run 52961631111 success（artifact
  `gateway-root-validation-52961631111-1`；VALIDATION_RESULT PASS；
  PASS=241 FAIL=0；TEST COMPLETE PASS=22 FAIL=0；独立 IPv6 smoke PASS）
  仅作前序通过证据。**最新 main@236fb43 run 52964317326 FAILED**
  （PASS=239 FAIL=2；TEST COMPLETE PASS=22 FAIL=0；VALIDATION_RESULT
  FAIL；artifact `gateway-root-validation-52964317326-1`；仅 E 段
  external PF reference ownership 两处失败：`stop disabled PF despite
  external enable reference`、`external PF enable reference release
  rc=1`；fe703ae..236fb43 仅文档/截图差异、无代码/脚本差异），
  待根因修复/复跑，不得宣称 main 236fb43 root PASS。历史 e6abdf2 run
  52929764216 FAIL（PASS=42 FAIL=12，`gateway service did not reach
  running`）保留为历史。当前剩余阻塞还包括修复后 CI 工件上的物理 Mac
  root/admin 与 Xiaomi 9 真机透明数据面/来源身份/停止恢复与 DHCP 恢复
  证据；T15 按 ADR-0022（Accepted）的 M1 生效范围仍产品未完成。

## Required final evidence

- [ ] Root-cause fix for main@236fb43 run 52964317326 failure (Section E
      external PF reference ownership: `stop disabled PF despite external
      enable reference`, `external PF enable reference release rc=1`) and
      main root CI green; prior fe703ae run 52961631111 PASS=241 FAIL=0 is
      equivalent-code history only; e6abdf2 run 52929764216 FAIL history
      retained; keep fail-closed, no fake Running.
- [ ] Xiaomi 9 standard Wi-Fi static-IP configuration on the fixed CI
      artifact: Desktop/Lite IPv4 TCP 80/443 HTTP/HTTPS/WSS evidence with
      `source_type=gateway`, default `unknown` and `--devices` `inferred`
      identity layers as applicable, stop/restart/recovery and DHCP
      restoration.
- [ ] Physical Mac root/admin Gateway data-plane revalidation (not CI VM).
- [ ] Under M1 (ADR-0022 Accepted, owner 2026-12-31 active scope): T15
      WP3–WP7 collection/routing-outcome/DNS/QUIC/IPv6/conditional-plaintext
      and real-device evidence; T14 cleanup recorded.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
