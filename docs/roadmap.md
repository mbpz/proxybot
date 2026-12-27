# Roadmap and status

Current CLI release: **2.1.1**, published as `minimal-v2.1.1` on 2026-12-26
(release run `51890630390`) for macOS arm64/x64 and Windows x64 with verified
checksums. Hosted CI run `51889312128` passed macOS/Windows tests and Pages run
`51889312113` succeeded; hosted CI is not physical-device acceptance. The
previous `minimal-v2.0.0` release remains published/unchanged. Explicit HTTP
proxy is the supported Core mode on macOS; Windows x64 physical-device (MIN-9)
and macOS Intel physical-device (MIN-10) lanes were canceled by the user because
hardware is unavailable — not passed and not pending. Gateway is macOS Beta.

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
- 2.1.1 isolated upgrade (local Apple M4, macOS 27.3.1 arm64, uid 501 non-root,
  temp HOME/CA/prefix/data-dir): 0.1.13→2.1.1 PASS=100/100 and fresh 2.1.1+purge
  PASS=32/32; old history/rules/passthrough/CA remains usable; new HTTP/HTTPS,
  HAR, integrity and uninstall retention recorded. Not external clean Mac or
  macOS system-keychain trust.
- 2.1.1 real Xiaomi Mi 10 (Android 13, same LAN) explicit proxy evidence: Chrome
  with Android user CA completed HTTP/HTTPS MITM/decryption; MIUI built-in
  browser HTTPS rejects user CA (documented limitation). Not Gateway phone path
  or macOS system trust.
- 2.1.1 hosted ephemeral macOS 26.7.3 ARM64 VM root Gateway subset (run
  `51898438567`): capability PASS, launchd PASS=22 FAIL=0, recovery failure/retry
  and crash-after-uninstall PASS; total PASS=54 FAIL=0. Not physical Mac;
  interactive sleep/wake, Wi-Fi/CIDR and real-phone Gateway remain uncovered.
- 2.1.1 external clean-host and macOS System-keychain trust path: hosted
  ephemeral macOS 26.7.3 ARM64 VM run `51904935024` on `main@c40bde2`,
  **PASS=87 FAIL=0**. Published arm64 install assets/digests verified; clean
  temporary install; explicit HTTP/HTTPS; dashboard/CA; SecureTransport curl
  untrusted→200 after System-keychain trust; ProxyBot decrypted capture;
  default uninstall retained data/CA; product `--purge --yes` removed cert,
  admin trust and data with residual check PASS. Evidence:
  `docs/status/2026-12-26-min11-clean-host-validation.md`. Not a physical Mac.

## Gated / not verified

- Automatic network reconfiguration on Wi-Fi/IP change (currently reports stale
  and requires explicit restart; launchd manages process existence only).
- Exact TUN ingress-to-request connection correlation and multiple devices
  behind one source IP/NAT (`connection_id` is proxy-side only; adapter deferred
  with triggers in ADR-0013).
- UDP/QUIC/DNS decryption and full DNS policy.
- More than two device tests.
- Certificate-pinned apps.
- External clean ARM64 published-install and macOS System-keychain trust are
  covered on a disposable hosted VM (`51904935024`, PASS=87/0), not on a
  physical Mac. Isolated local arm64 validation of published 2.0.0 assets is
  PARTIAL PASS (`docs/status/device-validation-2026-12-25.md`: 60/60 clean
  install/proxy/retention, 66/66 0.1.13→2.0.0); 2.1.1 isolated upgrade is
  100/100 plus fresh 32/32 (`docs/status/2026-12-26-upgrade-0.1.13-to-2.1.1.md`).
- Interactive sleep/wake, Wi-Fi/CIDR switching, real-phone Gateway routing and
  physical-Mac Gateway validation remain unverified; the Mi 10 evidence is
  explicit proxy only, not Gateway.
- Signed/notarized macOS distribution and Gatekeeper acceptance on a clean
  external Mac; published 2.0.0 and 2.1.1 macOS assets are checksum-verified but
  unsigned and unnotarized. MIN-23 adds a CI-secret-gated Developer ID/
  hardened-runtime/notarization workflow and fake-tool dry-run, but without
  Apple credentials the release gate is **BLOCKED** and no signed/notarized
  Gateway Release exists. Commercial/external distribution also requires
  qualified GPL-3.0 review and signing/notarization gates (ADR-0014,
  `docs/legal/sing-box.md`).
- Windows x64 physical-device lane (MIN-9) and macOS Intel physical-device lane
  (MIN-10) were canceled by the user due unavailable hardware — not passed and
  not pending; published ZIP/CI are not device acceptance.
- Automated non-interactive root macOS Gateway subset for 2.1.1 (launchd/pf/TUN/
  forwarding/recovery/crash-after-uninstall) passed hosted ephemeral run
  `51898438567` (`PASS=54 FAIL=0`); interactive sleep/Wi-Fi/CIDR/phone and
  physical-Mac validation remain outstanding. Tag publication and asset
  checksum verification are complete in the 2.1.1 release notes.

- **MIN-24 / GW-R9 acceptance matrix (2026-12-27, main@02f9467, NOT a Release):**
  automated matrix and local evidence are recorded in
  `docs/gateway-release-acceptance-matrix.md` /
  `docs/status/evidence/min24/` (crates/minimal tests, gateway runtime/compat/
  lease contracts, release build, Gateway CLI compat smoke 58 PASS, MIN-49 CLI
  27 PASS, Lite runtime 27 PASS, rc-smoke PASS=25, cargo-deny/inventory/UI).
  Device probe found no authorized Android (`adb devices -l` empty), no
  iPhone/`devicectl`, and no standard desktop WireGuard app/`wg`; physical
  iPhone/Android/desktop WG matrix is **BLOCKED/UNEXECUTED**. MIN-24 remains
  In Progress; no MIN-26 default switch or Release claim. Prior Mi 10
  explicit-proxy, hosted VM and loopback evidence are not physical Gateway
  acceptance.

## Next

1. Complete interactive sleep/wake, Wi-Fi/CIDR, real-phone Gateway routing and
   physical-Mac Gateway checks on an isolated interactive root host. The
   automated non-interactive root subset passed run `51898438567`; the MIN-24
   R9-D physical WireGuard matrix (real iPhone, Android, desktop WG client) is
   BLOCKED/UNEXECUTED in the current environment (see matrix/evidence). MIN-9
   (Windows physical) and MIN-10 (Intel physical) lanes are canceled due
   unavailable hardware, not pending.
2. Expand lifecycle fault injection and release packaging checks. Clean-host
   published install/System-keychain acceptance passed on hosted VM run
   `51904935024`; local upgrade and real Mi 10 explicit-proxy evidence are also
   recorded.
3. Complete signing/notarization and physical external-Mac Gatekeeper checks.
5. Revisit the ingress adapter only if an ADR-0013 trigger is met (shared-NAT
   attribution, per-connection ingress identity or stable device auth).
6. Complete macOS signing/notarization and qualified GPL-3.0 review before
   external/commercial distribution (ADR-0014).

See [status](status.md) and [release checklist](release-checklist.md).
