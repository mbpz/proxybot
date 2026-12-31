# MIN-86 / T15 final evidence slot

- **State:** OPEN — awaiting final evidence
- **Affects:** `mac-arm64-gateway-physical`, `xiaomi9-gateway`, `xiaomi9-t15`
- **Current status:** In Progress. The owner's 2026-12-28 ruling A remains:
  keep literal "all phone traffic through ProxyBot and captured" as the
  target. Supervisor review confirms T15's M1 is NOT owner-approved;
  ADR-0022's M1/M2/P options are not authorized and must not be recorded as
  an owner-approved M1. WP1 policy DTO (5dc8389), WP2 flow schema (80426e7),
  native WireGuard collector (79f260e) and WP2a TUN flow kernel PR #74
  (a33c40e, merged in e6abdf2) are merged; WP2b BPF/sing-box collector
  wiring, UI projection, IPv6 and persistence are not wired; no Xiaomi 9
  per-class physical matrix.

## Required final evidence

- [ ] Product owner re-confirms the effective scope/authorization; do not
      treat the unauthorized M1 (or M2/P) as approved.
- [ ] WP2b external sing-box/TUN BPF/pcap collector wiring with privacy and
      durable retention policy.
- [ ] WP3 IPv4 other TCP/UDP/non-TCP routing plus real counters; WP4 DNS/QUIC;
      WP5 IPv6 data plane/no bypass; WP6 conditional TLS/HTTP plaintext only
      if explicitly authorized.
- [ ] Xiaomi 9 physical per-class matrix and bypass evidence under the valid
      ruling; pinned/E2E must not be claimed as plaintext.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
