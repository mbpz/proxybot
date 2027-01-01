# Roadmap and status

Current CLI release: **2.3.0**, published as `minimal-v2.3.0` on 2027-01-01
(GitHub Release `ProxyBot CLI v2.3.0`; annotated tag `minimal-v2.3.0` ->
`b2e2b32`) for macOS arm64/x64 and Windows x64 with verified checksums; it is
an unsigned open-source community build including M1 per-class TUN/native-
WireGuard L3/L4 observation, payload-free flow evidence, IPv4/IPv6 forwarding
proofs, shared Lite/Desktop profile inputs and the Rust WireGuard Gateway
Release Candidate opt-in. The Desktop `desktop-v0.0.2-preview.2` is a separate
unsigned Preview GitHub prerelease (ad-hoc integrity signature only; not
Developer ID signed/notarized, not stable/GA/Apple-trusted); it bundles the
same-commit Lite 2.3.0 Gateway sidecar. Historical **2.2.0**, **2.1.1** and
`minimal-v2.0.0` remain published
and unchanged; hosted CI is not physical-device acceptance. Explicit HTTP
proxy is the supported Core mode on macOS; Windows x64 physical-device (MIN-9)
and macOS Intel physical-device (MIN-10) lanes were canceled by the user because
hardware is unavailable — not passed and not pending. Gateway is macOS Beta.

The current release closes the final FULLTEST/T14 recovery gate with the
owner-attested root gate reporting `PASS`, 12/12 checks and `BLOCKERS=0`.
Release evidence is recorded in
[`2027-01-01 release 2.3.0 / Preview 2`](release-2.3.0-preview2.md).
The installed products are two independent GitHub Releases from one commit:
Lite is the stable-named unsigned community CLI release; Desktop remains an
explicitly unsigned prerelease because signed/notarized stable distribution
credentials and physical OS runtime coverage are not part of the current gate.

Historical **2.1.1** combined the 2.1 quality work with the P1
stability/hardening batch and fixed the macOS arm64 runner label; the earlier
2.0.1 candidate was never published. The pushed `minimal-v2.1.0` tag is
preserved but produced no GitHub
Release: release run `51887485377` passed validate/Windows x64/macOS x64, while
the arm64 `macos-14` build was cancelled twice before runner allocation and
publish was skipped. 2.1.1 superseded it; its
release run `51890630390` completed successfully after one arm64 queue
cancellation and same-job rerun, and all 10 downloaded assets matched `.sha256`
and GitHub API digests. See `docs/status/2026-12-26-release-2.1.1.md` and
`docs/release-checklist.md` for evidence and remaining gates.

## Verified

The bullets below retain historical 2.0.0/2.1.1 acceptance records. Current
2.3.0 evidence is the release report linked above; historical release notes do
not imply that every older manual device lane was rerun.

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
- Open-source community distribution (ADR-0020, 2026-12-27): Apple App Store,
  Developer ID signing, notarization, stapling and Gatekeeper acceptance are
  **no longer release blockers or claimed**. Published 2.0.0/2.1.1/2.2.0/2.3.0 and future
  community macOS artifacts are checksum-verified **unsigned / not Developer ID
  signed / not notarized**; the release workflow has no Apple secrets/signing
  gate, rejects forged signed claims, and emits unsigned-community status
  reports. Arm64 linker ad-hoc signature is disclosed as non-Apple toolchain
  behavior; Gatekeeper may warn/block. Qualified GPL-3.0 review and six
  license-text `UNKNOWN` crates remain disclosed/not legal clearance (ADR-0014
  GPL boundary retained).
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
  iPhone/Android/desktop WG matrix is **BLOCKED/UNEXECUTED**. **Open-source
  closure (ADR-0020):** MIN-24 physical acceptance is recommended
  Canceled/non-blocking for community Preview, with evidence retained; no
  physical acceptance is claimed and any future GA claim must complete it.
- **MIN-26 decision (ADR-0020):** Gateway remains Beta; WireGuard remains RC
  opt-in; legacy default remains SingBox Beta compatibility; explicit
  `--transport singbox` is fallback/rollback; no GA/default switch/Release.
  Recommended Done as explicit Beta/RC decision.
- **MIN-23 closure (ADR-0020):** unsigned open-source community release
  workflow/manifest/checks/tests pass; Apple signing blocker removed; six
  license-text `UNKNOWN` crates disclosed (not legal clearance). Recommended
  Done.
- **MIN-15 cleanup:** MIN-23 closure + MIN-26 Beta/RC decision retire the
  "must switch to GA" parent expectation; recommended Done/Canceled cleanup.

## Next

1. Published `minimal-v2.3.0` now provides downloadable **unsigned community**
   assets including the M1 flow-evidence/forwarding foundations, shared profile
   inputs and Rust WireGuard Gateway RC; `desktop-v0.0.2-preview.2` packages the
   same-commit Lite 2.3.0 sidecar. Future code changes still need a new
   tag/Release owned by the maintainer.
2. Optional future GA/physical work (not a community Preview blocker): complete
   physical iPhone/Android/desktop WireGuard matrix (MIN-24), interactive
   sleep/wake/Wi-Fi/CIDR/real-phone Gateway checks, signing/notarization only if
   owner later chooses a signed distribution, and qualified GPL-3.0/license
   review before bundling/modifying/commercial distribution (ADR-0014/0020).
3. Revisit the ingress adapter only if an ADR-0013 trigger is met (shared-NAT
   attribution, per-connection ingress identity or stable device auth).

See [status](status.md) and [release checklist](release-checklist.md).
