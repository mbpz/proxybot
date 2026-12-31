# MIN-78 / T07 final evidence slot

- **State:** OPEN — awaiting final physical evidence + main root CI retry
- **Affects:** `mac-arm64-gateway-root-ci` (FAIL，当前承诺·阻塞发布，待修复/
  复跑), `mac-arm64-gateway-physical` (BLOCKED), `xiaomi9-gateway`
  (BLOCKED), `xiaomi9-wireguard` (UNEXECUTED), `xiaomi9-t15` (BLOCKED)
- **Current status:** In Progress/Todo. Host control/recovery/policy and
  WireGuard automated/root CI VM layers: PR #75/#80 fixes; root run
  52936754088 on 850eba2 PASS=204 FAIL=0; prior equivalent-code `fe703ae`
  (PR #87 feature HEAD) root run 52961631111 success（artifact
  `gateway-root-validation-52961631111-1`；VALIDATION_RESULT PASS；
  PASS=241 FAIL=0；TEST COMPLETE PASS=22 FAIL=0；独立 IPv6 smoke PASS；
  见 docs/status/2026-12-31-min78-t07-final-matrix.md 与
  docs/status/2026-12-31-min86-ipv6-gateway.md）。**最新 main@236fb43
  run 52964317326 FAILED**（PASS=239 FAIL=2；TEST COMPLETE PASS=22
  FAIL=0；VALIDATION_RESULT FAIL；artifact
  `gateway-root-validation-52964317326-1`；仅 E 段 external PF reference
  ownership 两处失败：`stop disabled PF despite external enable
  reference`、`external PF enable reference release rc=1`；
  fe703ae..236fb43 仅文档/截图差异、无代码/脚本差异），待修复/复跑，
  不得宣称 main 236fb43 root PASS。历史 e6abdf2 run 52929764216 FAIL
  与旧 5dc8389 run 52909794357 PASS=54/FAIL=0 均只作历史。物理 Mac root
  交互、Xiaomi 9 透明数据面与真机 WireGuard 客户端互通仍 BLOCKED/
  UNEXECUTED，不冒充 PASS。

## Required final evidence

- [ ] Root-cause fix for main@236fb43 Section E external PF reference
      ownership failure (run 52964317326, PASS=239 FAIL=2) and main root
      CI green; keep fail-closed, no fake Running; prior fe703ae run
      52961631111 PASS=241 FAIL=0 is equivalent-code history only.
- [ ] Physical Mac root/admin + Xiaomi 9 ordinary SingBox data plane and
      control/recovery revalidation with the fixed CI artifact.
- [ ] Advanced WireGuard physical interoperability (isolated WireGuard
      client, one-time peer import, VPN, handshake, TCP80/443 capture,
      DNS/53, QUIC/IPv6 fail-closed, rotate-server/reissue, cleanup) and
      policy/counter/recovery evidence.
- [ ] State clearly that the historical 5dc8389 root CI VM subset and the
      e6abdf2 failure are history only and do not replace physical
      Mac/Xiaomi 9 evidence.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
