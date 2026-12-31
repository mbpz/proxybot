# MIN-77 / T06 final evidence slot

- **State:** OPEN — awaiting final evidence
- **Affects:** `mac-arm64-gateway-physical`, `xiaomi9-gateway`, `xiaomi9-t15`
- **Current status:** FAIL (PF disabled while gateway reported running; handoff
  identity downgraded to `local_proxy`/`unknown`; fix PR #75 open)

## Required final evidence

- [ ] Merged PF enable/status fail-closed and handoff identity fix (PR #75)
      revalidated with a CI-built artifact on real root/TUN/pf.
- [ ] Xiaomi 9 standard Wi-Fi static-IP configuration: Desktop/Lite IPv4 TCP
      80/443 HTTP/HTTPS/WSS evidence with `source_type=gateway`, default
      `unknown` and `--devices` `inferred` identity layers as applicable,
      stop/restart/recovery and DHCP restoration.
- [ ] MIN-86 M1 boundary honoured and T14 cleanup recorded.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
