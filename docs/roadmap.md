# Roadmap and status

Current CLI release: **2.1.1**, published as `minimal-v2.1.1` on 2026-12-26
(release run `51890630390`) for macOS arm64/x64 and Windows x64 with verified
checksums. Hosted CI run `51889312128` passed macOS/Windows tests and Pages run
`51889312113` succeeded; hosted CI is not physical-device acceptance. The
previous `minimal-v2.0.0` release remains published/unchanged. Explicit HTTP
proxy is the supported Core mode on macOS; Windows x64 physical-device
acceptance remains a support gate. Gateway is macOS Beta.

**2.1.1** combines the 2.1 quality work with the P1 stability/hardening batch
and fixes the macOS arm64 runner label; the earlier 2.0.1 candidate was never
published. The pushed `minimal-v2.1.0` tag is preserved but produced no GitHub
Release: release run `51887485377` passed validate/Windows x64/macOS x64, while
the arm64 `macos-14` build was cancelled twice before runner allocation and
publish was skipped. 2.1.1 supersedes it as the actual published release; its
release run `51890630390` completed successfully after one arm64 queue
cancellation and same-job rerun, and all 10 downloaded assets matched `.sha256`
and GitHub API digests. See `docs/status/2026-12-26-release-2.1.1.md` and
`docs/release-checklist.md` for evidence and remaining gates.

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
- 2.1.1 release verification (non-root macOS arm64): safe per-argument copy-as-cURL,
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
  release.
- Signed/notarized macOS distribution and Gatekeeper acceptance on a clean
  external Mac; published 2.0.0 and 2.1.1 macOS assets are checksum-verified but
  unsigned and unnotarized. Commercial/external distribution also requires qualified
  GPL-3.0 review and signing/notarization gates (ADR-0014,
  `docs/legal/sing-box.md`).
- Windows x64 physical-device acceptance (proxy, CA page/trust, trusted-CA
  HTTPS, firewall and uninstall checks) before a Windows support claim; the
  published ZIP and hosted CI are not device acceptance.
- Automated non-interactive root macOS Gateway subset for 2.1.1 (launchd/pf/TUN/
  forwarding/recovery/crash-after-uninstall) passed hosted ephemeral run
  `51898438567` (`PASS=54 FAIL=0`); interactive sleep/Wi-Fi/CIDR/phone and
  physical-Mac validation remain outstanding. Tag publication and asset
  checksum verification are complete in the 2.1.1 release notes.

## Next

1. Complete interactive sleep/wake, Wi-Fi/CIDR and real-phone Gateway checks
   for 2.1.1 on an isolated interactive root host; complete Windows/Intel/phone
   physical-device acceptance. The automated non-interactive root subset passed
   run `51898438567`.
2. External Mac release-candidate acceptance on the published 2.1.1 GitHub
   release assets.
3. Upgrade validation from 0.1.13 and the previous data directory.
4. Expand lifecycle fault injection and release packaging checks.
5. Revisit the ingress adapter only if an ADR-0013 trigger is met (shared-NAT
   attribution, per-connection ingress identity or stable device auth).
6. Complete macOS signing/notarization and qualified GPL-3.0 review before
   external/commercial distribution (ADR-0014).

See [status](status.md) and [release checklist](release-checklist.md).
