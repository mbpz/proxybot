# MIN-86 / T15 final evidence slot

- **State:** OPEN — product-blocking / In Progress（M1 active scope）
- **Affects:** `mac-arm64-gateway-physical` (BLOCKED),
  `xiaomi9-gateway` (BLOCKED), `xiaomi9-t15` (BLOCKED, all
  acceptanceClass=release-blocking)
- **Current status:** In Progress / product-blocking. **ADR-0022 is
  Accepted** and records the product owner's 2026-12-31 decision choosing
  **M1** as the active scope: all in-scope traffic to the ProxyBot
  Wi-Fi-only Gateway gets at least L3/L4 packet/flow metadata; HTTP/HTTPS
  plaintext only when the client trusts the user CA and does not pin;
  pinned/E2E gets metadata only; out-of-scope (cellular, same-LAN,
  multicast/broadcast, traffic to a VPN endpoint, traffic not reaching the
  Mac) is explicitly excluded. **M1 is not pending and must not be
  described as unapproved; do not request another scope decision.**
  T15 remains product-blocking because M1's WP3–WP7 collection
  completeness, auditable routing outcome (current FlowOutcome=Unknown),
  DNS/QUIC/other protocols, real IPv6 LAN/phone IPv6/RA/sing-box outbound/
  no-bypass, conditional plaintext/pinning boundary, and real-device
  per-class matrix are incomplete — not because scope is unresolved.
  Merged slices: WP1 policy DTO (5dc8389), WP2 flow schema (80426e7),
  native WireGuard collector (79f260e), WP2a TUN flow kernel PR #74
  (a33c40e, merged e6abdf2), WP5 isolated IPv6 TUN/pf inet6 route-to/
  aggregate observation PR #87 @ fe703ae (merged 236fb43; root CI
  52961631111 PASS=241 FAIL=0; isolated IPv6 smoke PASS; runner en0 had
  only link-local, so no real IPv6 LAN/phone evidence). No T15 PASS.

## Required final evidence

- [ ] WP2b/WP3 per-class L3/L4 collection completeness and auditable
      routing outcome (forwarded/relayed/dropped; current FlowOutcome is
      Unknown) with deterministic tests and root VM evidence.
- [ ] WP4 DNS/QUIC/other protocols: policy and observation truth consistent
      (direct/uninspected or blocked/uninspected must not be written as
      captured/decrypted); real-device ordinary-App DNS/QUIC/fallback
      results; unproducible classes recorded UNEXECUTED.
- [ ] WP5 real IPv6 LAN prefix, phone IPv6-only/dual-stack, RA/reachability,
      sing-box IPv6 outbound, TCP/UDP/ICMPv6 classes, no in-scope bypass.
- [ ] WP6 conditional plaintext only with trusted user CA and no pinning;
      pinned/untrusted/non-HTTP paths stay L3/L4 metadata with honest
      error/passthrough classification; no pinning bypass.
- [ ] WP7 latest CI artifact + real root context + Xiaomi 9 standard Wi-Fi
      static IP, proxy off, shared CA installed: HTTP/HTTPS and at least
      one non-80/443/UDP/IPv6 class; read gateway status, flow_evidence,
      DB and pfctl evidence; restore DHCP/proxy after stop; record other
      classes per ordinary App/browser availability as PASS/BLOCKED/
      UNEXECUTED without simulation.
- [ ] pinned/E2E must not be claimed as application plaintext.

## Final evidence (fill when complete)

- Final commit:
- Artifact / SHA-256:
- Commands / exit codes:
- Evidence paths or URLs:
- Remaining limitations:
