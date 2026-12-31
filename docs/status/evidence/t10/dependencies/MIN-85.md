# MIN-85 / T14 final evidence slot

- **State:** OPEN — final mandatory cleanup gate, BLOCKED
- **Affects:** `xiaomi9-t14` (BLOCKED, acceptanceClass=release-blocking)
- **Current status:** Todo/BLOCKED. A supplemental Mi 9 cleanup record
  (proxy off/DHCP/WIFI VALIDATED/user CA=0) is not the final gate; T14 must
  run after T05/T06/T07/T15 physical/privileged tests complete. 当前
  验收分类为当前承诺·阻塞发布（MIN-85 open），不写 PASS。

## Required final evidence

- [ ] After all physical/privileged tests: owner standard-UI check on Xiaomi 9
      that Wi-Fi is restored to DHCP/automatic, proxy=off, VPN=off, ProxyBot
      user CA and phone downloads removed (keep unrelated CAs).
- [ ] Host: stop all test processes, release ports/leases, clean temporary
      profiles/CA/DB/sensitive evidence, root recheck of pf anchors and
      forwarding.
- [ ] Final connectivity and before/after recovery state evidence.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
