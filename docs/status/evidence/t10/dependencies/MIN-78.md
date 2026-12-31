# MIN-78 / T07 final evidence slot

- **State:** OPEN — awaiting final evidence
- **Affects:** `mac-arm64-gateway-root-ci`, `mac-arm64-gateway-physical`,
  `xiaomi9-gateway`, `xiaomi9-wireguard`, `xiaomi9-t15`
- **Current status:** In Progress/Todo. Historical root/TUN/pf/launchd/external
  sing-box control and recovery passed on main@5dc8389 in a GitHub-hosted
  ephemeral macOS arm64 VM (run 52909794357, PASS=54 FAIL=0), but PR #75 was
  merged into main@e6abdf2 and the new root Gateway CI run 52929764216 FAILED
  (CAPABILITY PASS; `gateway service did not reach running`; PASS=42
  FAIL=12). Physical Mac/Xiaomi 9 data plane and advanced WireGuard phone
  interoperability remain open.

## Required final evidence

- [ ] Root-cause fix of new main root CI run 52929764216 failure; new main
      root CI green (keep fail-closed, no fake Running).
- [ ] Physical Mac root/admin + Xiaomi 9 ordinary SingBox data plane and
      control/recovery revalidation with a final CI artifact.
- [ ] Advanced WireGuard physical interoperability (isolated WireGuard client,
      one-time peer import, VPN) and policy/counter/recovery evidence.
- [ ] State clearly that the historical 5dc8389 root CI VM subset (run
      52909794357) is CI VM evidence only and does not replace e6abdf2 or the
      final candidate.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
