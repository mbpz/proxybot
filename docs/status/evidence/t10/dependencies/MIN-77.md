# MIN-77 / T06 final evidence slot

- **State:** OPEN — awaiting final evidence
- **Affects:** `mac-arm64-gateway-root-ci`, `mac-arm64-gateway-physical`,
  `xiaomi9-gateway`, `xiaomi9-t15`
- **Current status:** FAIL. PR #75 (PF enable/status fail-closed + handoff
  identity fix) is merged as 701c4f5 in main@e6abdf2, but the new main root
  Gateway CI run 52929764216 FAILED after CAPABILITY PASS: real launchd
  explicit start/restart repeatedly reported `gateway service did not reach
  running`, summary PASS=42 FAIL=12, VALIDATION_RESULT FAIL. Xiaomi 9 real
  recheck on a new CI artifact is still pending.

## Required final evidence

- [ ] Root-cause fix after PR #75 merge; new main root CI green (run
      52929764216 currently FAIL, PASS=42 FAIL=12) with fail-closed health
      kept, not relaxed to fake Running.
- [ ] Xiaomi 9 standard Wi-Fi static-IP configuration: Desktop/Lite IPv4 TCP
      80/443 HTTP/HTTPS/WSS evidence with `source_type=gateway`, default
      `unknown` and `--devices` `inferred` identity layers as applicable,
      stop/restart/recovery and DHCP restoration.
- [ ] T15 progress under the owner's 2026-12-28 ruling A (literal
      all-traffic capture); M1/M2/P are not owner-authorized and must not be
      treated as the approved boundary; T14 cleanup recorded.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
