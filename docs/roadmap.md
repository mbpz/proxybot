# Roadmap and status

Current CLI release: **2.0.0**, published as `minimal-v2.0.0` (2026-11-02;
release run `41451429010`) for macOS arm64/x64 and Windows x64 with checksums.
Hosted CI run `41450530110` passed macOS/Windows tests, packaging, Windows web
UI/CA startup and explicit HTTP proxy smoke; hosted CI is not physical-device
acceptance. Explicit HTTP proxy is the supported Core mode on macOS; Windows x64
physical-device acceptance remains a support gate. Gateway is macOS Beta.

## Verified

- HTTP/HTTPS capture through an explicit proxy with local CA.
- WebSocket frames, SQLite history, HAR export, rules.
- Gateway TUN/sing-box/Hudsucker path with HTTP/80 adapter and QUIC policy.
- Supervisor start/stop/status, launchd service, stale/orphan recovery.
- Two-device source-IP routing without identity crossover.
- Source/unknown filtering UI and offset pagination (2.0, browser verified);
  cursor pagination and filtered live updates are unreleased 2.1 local tests.
- Sleep/wake, Wi-Fi loss/reconnect, cross-network stale detection and cleanup.

## Gated / not verified

- Automatic network reconfiguration on Wi-Fi/IP change (currently reports stale
  and requires explicit restart; launchd manages process existence only).
- Exact TUN ingress-to-request connection correlation and multiple devices
  behind one source IP/NAT (`connection_id` is proxy-side only; adapter deferred
  with triggers in ADR-0013).
- UDP/QUIC/DNS decryption and full DNS policy.
- More than two device tests.
- Certificate-pinned apps.
- Clean external Mac, macOS Intel real-machine install, GitHub download path
  and 0.1.13 → 2.0.0 upgrade acceptance for the published 2.0.0 assets.
- Signed/notarized macOS distribution and Gatekeeper acceptance on a clean
  external Mac; current 2.0.0 macOS assets are checksum-verified but unsigned
  and unnotarized. Commercial/external distribution also requires qualified
  GPL-3.0 review and signing/notarization gates (ADR-0014,
  `docs/legal/sing-box.md`).
- Windows x64 physical-device acceptance (proxy, CA page/trust, trusted-CA
  HTTPS, firewall and uninstall checks) before a Windows support claim; the
  published ZIP and hosted CI are not device acceptance.

## Next

1. Windows physical-device acceptance for explicit proxy capture.
2. External Mac release-candidate acceptance on the GitHub 2.0.0 assets.
3. Upgrade validation from 0.1.13.
4. Expand lifecycle fault injection and release packaging checks.
5. Revisit the ingress adapter only if an ADR-0013 trigger is met (shared-NAT
   attribution, per-connection ingress identity or stable device auth).
6. Complete macOS signing/notarization and qualified GPL-3.0 review before
   external/commercial distribution (ADR-0014).

See [status](status.md) and [release checklist](release-checklist.md).
