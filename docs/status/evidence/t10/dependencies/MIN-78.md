# MIN-78 / T07 final evidence slot

- **State:** OPEN — awaiting final evidence
- **Affects:** `mac-arm64-gateway-physical`, `xiaomi9-gateway`,
  `xiaomi9-wireguard`, `xiaomi9-t15`
- **Current status:** Todo. Root/TUN/pf/launchd/external sing-box control and
  recovery passed on a GitHub-hosted ephemeral macOS arm64 VM (run
  52909794357, PASS=54 FAIL=0); physical Mac/Xiaomi 9 data plane and advanced
  WireGuard phone interoperability remain open.

## Required final evidence

- [ ] Physical Mac root/admin + Xiaomi 9 ordinary SingBox data plane and
      control/recovery revalidation with a final CI artifact.
- [ ] Advanced WireGuard physical interoperability (isolated WireGuard client,
      one-time peer import, VPN) and policy/counter/recovery evidence.
- [ ] State clearly that the root CI VM subset (run 52909794357) is CI VM
      evidence only.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
