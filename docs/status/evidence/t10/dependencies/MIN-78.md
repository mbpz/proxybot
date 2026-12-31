# MIN-78 / T07 final evidence slot

- **State:** FINAL — MIN-78/T07 Done（PR #94 合并 `561ebf0`）
- **Affects:** `mac-arm64-gateway-root-ci` (PASS，不再阻塞),
  `mac-arm64-gateway-physical` (BLOCKED), `xiaomi9-gateway` (BLOCKED),
  `xiaomi9-wireguard` (UNEXECUTED), `xiaomi9-t15` (BLOCKED)
- **Current status:** Done（自动/真实进程/root VM 层；物理层交付 MIN-77/68/86 handoff）。Host control/
  recovery/policy and WireGuard automated/root CI VM layers passed:
  PR #75/#80 fixes; PR #90 (c4e99c9, head dbee407) fixed released PF token
  reuse / external PF owner loss: root run 52966066778 SUCCESS
  (PASS=241 FAIL=0, TEST COMPLETE PASS=22 FAIL=0, Section E all PASS,
  artifact `gateway-root-validation-52966066778-1`); after PR #91 merge
  (fec6fb9, merged main 9a8ada3, flow-class L3/L4 observation counters
  slice), root run 52968324435 SUCCESS (PASS=241 FAIL=0, TEST COMPLETE
  PASS=22 FAIL=0, peer matrix 46/46, Section E all PASS, artifact
  `gateway-root-validation-52968324435-1`; code/workflow equivalent to main
  9a8ada3). main@9a8ada3 root run 52969406498 pending/queued at closeout;
  do not claim main 9a8ada3 root PASS until complete. Historical
  main@236fb43 run 52964317326 FAILED (PASS=239 FAIL=2, Section E external
  PF reference ownership) fixed by PR #90 and retained as history;
  historical e6abdf2 run 52929764216 FAIL and old 5dc8389 run 52909794357
  PASS=54/FAIL=0 are history only. Physical Mac root interaction, Xiaomi 9
  transparent data plane and real-device WireGuard client interoperability
  remain BLOCKED/UNEXECUTED; not PASS.

## Required final evidence

- [x] Root-cause fixes and fixed-code root CI green: PR #90 run
      52966066778 SUCCESS and PR #91 run 52968324435 SUCCESS (PASS=241
      FAIL=0, peer 46/46, Section E all PASS; equivalent to main 9a8ada3).
      main 9a8ada3 run 52969406498 still pending at closeout. Keep
      fail-closed, no fake Running.
- [ ] Physical Mac root/admin + Xiaomi 9 ordinary SingBox data plane and
      control/recovery revalidation with a fixed CI artifact (including
      PR #90 PF token fix).
- [ ] Advanced WireGuard physical interoperability (isolated WireGuard
      client, one-time peer import, VPN, handshake, TCP80/443 capture,
      DNS/53, QUIC/IPv6 fail-closed, rotate-server/reissue, cleanup) and
      policy/counter/recovery evidence.
- [ ] State clearly that the historical 5dc8389 root CI VM subset and the
      e6abdf2/236fb43 failures are history only and do not replace physical
      Mac/Xiaomi 9 evidence.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
