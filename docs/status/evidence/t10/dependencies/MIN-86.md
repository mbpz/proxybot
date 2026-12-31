# MIN-86 / T15 final evidence slot

- **State:** OPEN — awaiting final evidence
- **Affects:** `mac-arm64-gateway-physical`, `xiaomi9-gateway`, `xiaomi9-t15`
- **Current status:** In Progress. Owner accepted option M1 (L3/L4 metadata
  for in-scope traffic plus conditional TLS/HTTP plaintext; pinned/E2E
  metadata-only). WP1 policy DTO (5dc8389), WP2 flow schema (80426e7) and
  native WireGuard collector (79f260e) are merged; WP2a TUN flow kernel PR
  #74 (a33c40e) is open; BPF/sing-box collector, UI projection, IPv6 and
  persistence are not wired; no Xiaomi 9 per-class physical matrix.

## Required final evidence

- [ ] WP2 external sing-box/TUN BPF/pcap collector wiring with privacy and
      durable retention policy.
- [ ] WP3 IPv4 other TCP/UDP/non-TCP routing plus real counters; WP4 DNS/QUIC;
      WP5 IPv6 data plane/no bypass; WP6 conditional TLS/HTTP plaintext under
      M1 only.
- [ ] Xiaomi 9 physical per-class matrix and bypass evidence under M1;
      pinned/E2E metadata-only must not be claimed as plaintext.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
