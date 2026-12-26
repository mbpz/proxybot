# Roadmap and status

Current CLI release: **2.0.0**, published as `minimal-v2.0.0` (2026-11-02;
release run `41451429010`) for macOS arm64/x64 and Windows x64 with checksums.
Hosted CI run `41450530110` passed macOS/Windows tests, packaging, Windows web
UI/CA startup and explicit HTTP proxy smoke; hosted CI is not physical-device
acceptance. Explicit HTTP proxy is the supported Core mode on macOS; Windows x64
physical-device acceptance remains a support gate. Gateway is macOS Beta.

A **2.1.1** recovery release candidate is prepared locally, combining the 2.1
quality work with the P1 stability/hardening batch and fixing the macOS arm64
runner label; the earlier 2.0.1 candidate was never published. The pushed
`minimal-v2.1.0` tag is preserved but produced no GitHub Release: release run
`51887485377` passed validate/Windows x64/macOS x64, while the arm64 `macos-14`
build was cancelled twice before runner allocation and publish was skipped.
2.1.1 supersedes it as the actual release candidate. Hosted CI run
`51883317657` passed the pre-version-bump `1b13a9b`; CI on the final 2.1.1
version commit is pending, and 2.1.1 is not tagged or published. Local/hosted
verification and remaining gates are in
`docs/status/2026-12-26-release-2.1.1.md` and `docs/release-checklist.md`.

## Verified

The bullets below are historical 2.0.0/earlier acceptance records unless marked
local; they are not a 2.1.1 sign-off (see the 2.1.1 pending gates above).

- HTTP/HTTPS capture through an explicit proxy with local CA.
- WebSocket frames, SQLite history, HAR export, rules.
- Gateway TUN/sing-box/Hudsucker path with HTTP/80 adapter and QUIC policy.
- Supervisor start/stop/status, launchd service, stale/orphan recovery.
- Two-device source-IP routing without identity crossover.
- Source/unknown filtering UI and offset pagination (2.0, browser verified);
  cursor pagination and filtered live updates are 2.1 local tests.
- Sleep/wake, Wi-Fi loss/reconnect, cross-network stale detection and cleanup.
- 2.1.1 local candidate (non-root macOS arm64): safe per-argument copy-as-cURL,
  Gateway recovery failure/retry fault injection, tag-commit-bound release
  workflow, merged 2.1 code/tests, package smoke. These are local results, not
  hosted CI or physical-device acceptance.

## Gated / not verified

- Automatic network reconfiguration on Wi-Fi/IP change (currently reports stale
  and requires explicit restart; launchd manages process existence only).
- Exact TUN ingress-to-request connection correlation and multiple devices
  behind one source IP/NAT (`connection_id` is proxy-side only; adapter deferred
  with triggers in ADR-0013).
- UDP/QUIC/DNS decryption and full DNS policy.
- More than two device tests.
- Certificate-pinned apps.
- Separate external clean Mac, macOS Intel real-machine install, and
  real-phone/remote-LAN/system-keychain acceptance for the published 2.0.0
  assets. Isolated local arm64 validation of the published 2.0.0 assets is
  PARTIAL PASS in `docs/status/device-validation-2026-12-25.md` (60/60 clean
  install/proxy/retention checks and 66/66 0.1.13 → 2.0.0 upgrade checks); it
  does not close the external-hardware gates.
- 0.1.13 → 2.1.1 and clean macOS ARM64 upgrade acceptance for the 2.1.1
  candidate.
- Signed/notarized macOS distribution and Gatekeeper acceptance on a clean
  external Mac; published 2.0.0 and prepared 2.1.1 macOS assets are checksum-verified but
  unsigned and unnotarized. Commercial/external distribution also requires qualified
  GPL-3.0 review and signing/notarization gates (ADR-0014,
  `docs/legal/sing-box.md`).
- Windows x64 physical-device acceptance (proxy, CA page/trust, trusted-CA
  HTTPS, firewall and uninstall checks) before a Windows support claim; the
  published ZIP and hosted CI are not device acceptance.
- 2.1.1 tag publication, published asset checksum verification and root-isolated
  macOS Gateway validation (pf/TUN/forwarding/launchd).

## Next

1. Run root-isolated macOS Gateway checks and recovery-failure injection for the
   2.1.1 candidate; complete Windows/Intel/phone physical-device acceptance.
2. Push the final 2.1.1 version commit and wait for its hosted CI; then push
   annotated `minimal-v2.1.1` and verify published asset checksums.
3. External Mac release-candidate acceptance on the GitHub release assets.
4. Upgrade validation from 0.1.13 and the previous data directory.
5. Expand lifecycle fault injection and release packaging checks.
6. Revisit the ingress adapter only if an ADR-0013 trigger is met (shared-NAT
   attribution, per-connection ingress identity or stable device auth).
7. Complete macOS signing/notarization and qualified GPL-3.0 review before
   external/commercial distribution (ADR-0014).

See [status](status.md) and [release checklist](release-checklist.md).
