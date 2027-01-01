# Gateway/ProxyBot release checklist

The prepared 2.0.1 candidate was never tagged or published and is superseded by
2.1.1; its historical record is `docs/status/2026-12-25-release-2.0.1.md`.
The pushed `minimal-v2.1.0` tag is preserved but produced no GitHub Release:
release run `51887485377` passed validate/Windows x64/macOS x64, while the arm64
`macos-14` build was cancelled twice before runner allocation and publish was
skipped. This checklist covers historical 2.1.1 release evidence (the pushed 2.1.0 tag remains
unreleased) and the **published 2.3.0 / Desktop Preview 2 sections below**.
Latest published Lite release is **2.3.1** (`minimal-v2.3.1`,
2027-01-01T09:38:38Z); the current Desktop is unsigned prerelease
`desktop-v0.0.2-preview.3` from the same commit. Historical 2.3.0, Preview 2,
2.2.0, 2.1.1 and 2.0.0 releases remain unchanged. Source version is **2.3.1**
and includes the M1 coverage foundations, shared Lite/Desktop profile inputs,
the Rust WireGuard Gateway RC and simplified beginner onboarding.

Gateway is Beta. The items below are the evidence/release gates, not a wish
list; normally every blocking gate must pass before a general-availability
release. Evidence levels are kept separate: published assets, hosted CI results,
local verification, and physical-device/root-isolated acceptance. **CI is not
physical-device evidence.** Items checked below as local verification do not
sign off hosted CI, root-isolated macOS, or device acceptance.

**Open-source community policy (ADR-0020, 2026-12-27):** ProxyBot is an
open-source community edition distributed outside the Apple App Store. Apple
Developer ID credentials, notarization, stapling, Gatekeeper acceptance and an
App Store listing are **no longer release blockers or claimed**. macOS
community artifacts are labelled **unsigned / not Developer ID signed / not
notarized**; the release workflow performs no Apple signing or ad-hoc signing
step (the Rust linker may attach an ad-hoc linker signature on arm64, which is
not Apple signing/notarization/Gatekeeper acceptance). Gatekeeper may warn or
block unsigned downloads; no frictionless Gatekeeper claim is made. The 2.1.1
items below are historical/scoped release evidence; the current closure policy
and MIN-23/MIN-24/MIN-26/MIN-15 decisions are recorded in ADR-0020 and
`docs/status/2026-12-27-gateway-opensource-closure.md`.

## 2.3.1 release — published `minimal-v2.3.1` and `desktop-v0.0.2-preview.3`

- [x] **One final commit / two channels:** annotated `minimal-v2.3.1` and
  `desktop-v0.0.2-preview.3` peel to
  `8b198bfe64dd522fab857a9bf60aa1d65d67a693`; Lite version/lock is `2.3.1`,
  Desktop remains `0.0.2` with Preview number 3.
- [x] **Pre-tag CI:** release PR #121 passed all 9 checks on `a0d10c5`, including
  Minimal macOS/Windows tests, supply chain and release contracts. Generated
  Lite license inventory/SBOM/notice metadata was refreshed for 2.3.1.
- [x] **Lite publication:** run `53118834055` succeeded and published the
  non-draft/non-prerelease `ProxyBot CLI v2.3.1` at
  2027-01-01T09:38:38Z with exactly three installation archives.
- [x] **Desktop publication:** run `53118833962` succeeded and published the
  unsigned prerelease `desktop-v0.0.2-preview.3` at
  2027-01-01T09:44:47Z with exactly one installation archive bundling the
  Lite 2.3.1 Gateway sidecar.
- [x] **Downloaded-asset verification:** all four assets matched GitHub Release
  API SHA-256 digests; extracted Lite arm64 and Desktop sidecar both reported
  `proxybot 2.3.1`, and Desktop reported bundle version `0.0.2`.
- [x] **Public download simplification:** checksum sidecars, release-hosted
  scripts, manifests, SBOM, license reports, signing reports and compile-boundary
  records remain CI inputs and are not public Release assets.
- [x] **Evidence:** `docs/release-2.3.1-preview3.md`; no physical-device or
  Apple signing/notarization acceptance is inferred.

## 2.3.0 release — published `minimal-v2.3.0` and `desktop-v0.0.2-preview.2`

- [x] **One final commit / two channels:** annotated `minimal-v2.3.0` and
  `desktop-v0.0.2-preview.2` both point at
  `b2e2b32e5c995b45b88d2e93606af96cfc68c04b`; Lite version/lock is `2.3.0`,
  Desktop version/lock is `0.0.2` with Preview number 2.
- [x] **Pre-tag validation:** PR #117 Minimal CI passed macOS and Windows tests,
  packaging and supply-chain checks. Release inventory/SBOM/notices were
  regenerated for 2.3.0 and `--check` passed.
- [x] **Lite publication:** GitHub Actions run `53102427040` succeeded and
  published non-draft/non-prerelease `minimal-v2.3.0` at
  2027-01-01T06:58:33Z with 13 assets. Downloaded archive SHA-256 values were
  verified for macOS arm64 (`97094abf…081f`), macOS x64 (`addc6dd9…b914`) and
  Windows x64 (`f986564f…01df`).
- [x] **Desktop Preview publication:** GitHub Actions run `53102427158`
  succeeded and published unsigned prerelease
  `desktop-v0.0.2-preview.2` at 2027-01-01T07:01:35Z. The archive SHA-256 is
  `673a0ac1…a070f69c`, and its bundled arm64 sidecar is Lite 2.3.0. Windows x64
  remains compile-only with no Desktop Preview asset.
- [x] **Final recovery/signoff:** owner-attested root gate passed 12/12 checks
  with `BLOCKERS=0`; Linear MIN-85/T14 and parent MIN-71 are Done.
- [x] **Truthful boundaries:** signed/notarized Desktop stable remains absent
  and fail-closed; no physical Windows/Intel device acceptance or real-phone
  IPv6 is claimed by these CI artifacts. Exact release evidence is in
  [2027-01-01 release report](release-2.3.0-preview2.md).

## Historical 2.2.0 release — published `minimal-v2.2.0` (2026-12-27T13:31:49Z)

This section is the authoritative checklist for the **unsigned open-source community
2.2.0 release**, now published at GitHub Release `ProxyBot CLI v2.2.0` / tag
`minimal-v2.2.0`. Historical 2.1.1 sections below remain unchanged.

- [x] **Version/lock consistency:** `minimal/Cargo.toml` and `minimal/Cargo.lock`
  (`proxybot-min`) are **2.2.0**; version-sensitive tests and CHANGELOG updated;
  no Rust business logic changed.
- [x] **Release content:** `minimal/CHANGELOG.md` `[2.2.0]` records an unsigned
  community build containing the Rust WireGuard Gateway RC opt-in
  (`--transport wireguard`), Gateway remains Beta, legacy default remains
  SingBox Beta compatibility, explicit `--transport singbox` fallback, physical
  iPhone/Android/desktop matrix incomplete (MIN-24), and no Apple Developer ID/
  notarization/stapling/Gatekeeper claim. Published 2.1.1 predates Gateway.
- [x] **Unsigned community workflow/manifest:** `minimal-release.yml` has no
  Apple secrets/signing gate; unsigned-community status reports are required;
  manifest rejects forged signed/notarized claims (`test-release-assets-and-signing.sh`
  PASS=7); version/lock validator PASS=11; license inventory `--check` OK
  (300 locked/258 release union/255 external release, 6 `UNKNOWN` text crates
  disclosed, no sing-box/GPL archive entry); local Rust/CLI tests pass.
- [x] **Docs:** README/README.zh-CN, `minimal/README.md`, `docs/releasing.md`,
  `docs/gateway-release-notes.md`, `docs/status.md`, getting-started/index
  (EN/ZH) now describe live 2.2.0 / `minimal-v2.2.0` and keep historical 2.1.1
  evidence clearly labeled.
- [x] **Release published:** annotated tag `minimal-v2.2.0` and GitHub Release
  `ProxyBot CLI v2.2.0` exist (published 2026-12-27T13:31:49Z; 14 assets
  including macOS arm64/x64, Windows x64 ZIP, checksums, install/uninstall,
  manifest and unsigned reports verified via `gh release view`). Linear updates
  are handled by supervisor.
- [x] **Non-claims:** no Apple Developer ID/notarization/stapling/Gatekeeper
  acceptance, no App Store listing, no physical iPhone/Android/desktop
  WireGuard acceptance, no qualified GPL legal clearance; Gatekeeper may
  warn/block unsigned downloads.

**2.1.1 release decision (2026-12-26, maintainer/supervisor):** maintainer and
supervisor authorized publishing 2.1.1 with the limitations disclosed
in the release notes and docs, and 2.1.1 is now published. The non-interactive
root macOS subset is recorded below from hosted run `51898438567`. The external
clean ARM64 published-install and macOS System-keychain trust path is recorded
below from hosted VM run `51904935024` (**PASS=87/0**, not a physical Mac).
Remaining interactive/physical-root Gateway checks, physical-Mac interactive
Gateway acceptance and Windows/Intel physical lanes (Canceled due unavailable
hardware, not passed) remain **NOT passed and unchecked**. Apple Developer ID
signing/notarization/Gatekeeper was not passed/claimed historically and under
ADR-0020 is **no longer required or claimed** for the unsigned open-source
community edition. Physical phone
explicit-proxy HTTP/HTTPS evidence is checked below with the MIUI limitation
recorded. This is a scoped release decision for 2.1.1 only; it does not claim
every blocking item passed, does not sign off those gates, and does not waive
the requirements for future releases. Gateway remains Beta.

## 2.1.1 release — local verification completed before publishing (2026-12-26)

Checked from local worktree evidence only (macOS 27.3.1 arm64, uid 501,
non-root):

- [x] **MIN-2 / PB-01:** copy-as-cURL uses per-argument POSIX `sh`/`zsh`
  serialization with explicit shell selection; fixed inert samples round-trip
  through real shells to argv; NUL, lone surrogates, truncated/unavailable or
  non-UTF-8 bodies, and decoded-body rewrites fail closed with no partial
  command; Windows copy is hidden. Matching non-default Host/port is preserved,
  ambiguous Host headers fail closed, legacy schema migration and local real
  curl server tests pass. Node tests 12/12. Evidence: commit `682d683`,
  hardening `b8c8c3e`, `minimal/web/curl.test.mjs`.
- [x] **MIN-3 / PB-02:** stop/supervisor/uninstall-service preserve
  `recovery_failed` plus aggregated diagnostics, return non-zero on failure,
  continue remaining cleanup, retry to `stopped` only after recovery, and report
  launchd bootout/plist/service-inspection failures. Fake-system fault-injection
  tests pass (merged Rust suite 55/55). Evidence: commit `c43aad2`, hardening `c07a707`/`19083a2`,
  `docs/status/2026-12-25-min3-gateway-recovery.md`.
- [x] **MIN-4 / PB-03:** release is tag-push only; validation/build/publish bind
  the same resolved annotated-tag commit and re-check it before publish; manual
  trial build is separate and read-only. Validator tests PASS=11, workflow YAML
  parses, CI pins setup-python 3.12, and the validator guard checks that the
  Windows smoke reads paginated `/api/requests` items; tag immutability remains
  an external maintainer gate. Evidence: commit `70bea9e`, hardening `384746e`,
  `docs/status/2026-12-25-min4-release-tag-binding.md`.
- [x] **Integration of 2.1 quality work:** connection-scoped metadata, filtered
  SSE + stable `(ts, id)` cursor pagination, streaming full-window/exact-host
  HAR and TLS/UI fixes are consolidated with the P1 changes into 2.1.1. Merged
  Rust suite 55/55; TLS hints 5/5; UI regression 3/3.
- [x] **Single-source version:** CLI is 2.1.1 in `minimal/Cargo.toml`, synced in
  `minimal/Cargo.lock`; `cargo test --locked` passes; the update help example
  uses the compiled package version.
- [x] **Local package smoke:** local `sh minimal/package.sh` builds a 2.1.1
  macOS arm64 archive; `proxybot --version` reports `proxybot 2.1.1`;
  `sh minimal/rc-smoke-test.sh` covers local archive checksum/install/HTTP/
  HTTPS/uninstall (18/18). Local archive SHA-256
  `d9836bf7c7f695cdc3dd00cc4cac21de1ce0baafc4164c82355d5d96876bccd8`
  (not a published asset).
- [x] **Isolated 0.1.13→2.1.1 upgrade (local only):** published 0.1.13 and
  2.1.1 assets verified; local macOS 27.3.1 arm64 uid 501 non-root with temp
  HOME/prefix/temp CA/data-dir: upgrade **PASS=100 FAIL=0**, fresh 2.1.1+purge
  **PASS=32 FAIL=0**. Old history/rule/passthrough/CA PEM+key hash/fingerprint/
  mode 600 preserved; new HTTP/HTTPS, HAR, SQLite integrity and uninstall data
  retention passed. Evidence:
  `docs/status/2026-12-26-upgrade-0.1.13-to-2.1.1.md`. This is not an external
  clean Mac and does not verify macOS system-keychain/system trust (`curl
  --cacert`/temp CA only).
- [x] **Release notes/changelog:** 2.1.1 changelog and
  `docs/status/2026-12-26-release-2.1.1.md` label Gateway Beta and list limits/
  outstanding evidence; the 2.1.0 tag failure is retained as preserved,
  unreleased history and 2.0.1 remains an unpublished, superseded record.
- [x] **Historical release facts preserved:** `minimal-v2.0.0` tag object
  `249e5a5757c1fc87a22eb0b59dc7ac774da534e1`, commit
  `1fa466efb6fde588f4eef7f0fcf3c6e606b0e183`; no tag or Release was moved or
  deleted by this work. The pushed `minimal-v2.1.0` tag is also preserved
  (unreleased); its failed run is recorded above.

## 2.1.1 remaining gates — historical (publication complete; device/root NOT passed; Apple signing superseded by ADR-0020)

Publication, hosted CI, tag and asset verification are complete and checked
below. The maintainer-approved 2.1.1 release decision permitted publication
with the remaining disclosed gaps; those gaps are not signed off and stay
unchecked.

### Hosted CI and publication

- **2.1.0 release attempt (historical, preserved):** run `51887485377` on
  `minimal-v2.1.0` (tag commit `3a6409d`) passed validate, Windows x64 and
  macOS x64; the arm64 build with `macos-14` was cancelled twice before runner
  allocation and publish was skipped. No GitHub Release/assets exist for 2.1.0.
  Do not delete or move the pushed tag.
- [x] Minimal CLI CI passes on the exact final 2.1.1 version commit `5eba36e`
  (hosted macOS and Windows jobs): run `51889312128` success; Pages run
  `51889312113` success. Pre-version-bump run `51883317657` on `1b13a9b` also
  passed historically. CI is not physical-device evidence.
- [x] Annotated `minimal-v2.1.1` tag (object `11f20e0a...`) points at the final
  CI-tested release commit `5eba36e8d6875162e2dd4b2a7c78db3be9f474fe`; tag
  release run `51890630390` validate/build/publish succeeded (arm64 first queue
  attempt cancelled after 15 minutes due capacity; same-job rerun succeeded),
  with publish re-verification of the tag and resolved commit.
- [x] GitHub Release `ProxyBot CLI v2.1.1` published from tag `minimal-v2.1.1`
  (draft false, prerelease false, published `2026-12-26T03:49:54Z`); 10 assets
  downloaded and verified against `.sha256` files and GitHub API digests; sizes,
  hashes, archive contents and binary version checks recorded in
  `docs/status/2026-12-26-release-2.1.1.md`. Windows `.sha256` CRLF requires
  `tr -d '\r'` for Unix `shasum -c`; digest itself verified.
- [x] Release notes/changelog published with the real evidence level and support
  boundaries.

### Platform and device acceptance (real hardware; CI is not evidence)

- [x] External clean macOS ARM64 published-install evidence for 2.1.1:
  disposable GitHub-hosted macOS 26.7.3 ARM64 VM run `51904935024`,
  **PASS=87 FAIL=0** (`docs/status/2026-12-26-min11-clean-host-validation.md`);
  published assets/digests verified and installed into fresh temp HOME/prefix/
  data. Upgrade from previous user data is covered separately by the local
  isolated temp-HOME 0.1.13→2.1.1 PASS=100/100 above. Neither is a physical Mac.
- [ ] **Canceled — hardware unavailable (MIN-10), not passed:** macOS Intel
  physical-device install, explicit proxy HTTPS, and uninstall for 2.1.1.
- [ ] **Canceled — hardware unavailable (MIN-9), not passed:** Windows x64
  physical device (unzip/start, proxy/CA HTTPS capture, firewall prompt,
  uninstall/data retention). Historical Windows CI (`41450530110`, 2.0.0) is
  not physical-device evidence.
- [x] Physical phone via explicit proxy records HTTP and HTTPS after trusting
  the CA for 2.1.1: real Xiaomi Mi 10 Android 13, same LAN, ProxyBot 2.1.1;
  Chrome with Android user CA completed HTTPS MITM/decryption and HTTP capture.
  MIUI built-in browser rejects user CA for HTTPS (documented limitation).
  Evidence: `docs/status/2026-12-26-physical-android-phone-validation.md`.
  This is explicit proxy only, not Gateway phone routing or macOS system trust.
- [x] Hosted clean external macOS ARM64 GitHub-release asset acceptance and
  macOS System-keychain trust: run `51904935024` passed download/SHA/API digest,
  explicit HTTP/HTTPS, dashboard/CA, SecureTransport pre-fail/post-200 with
  ProxyBot decrypted capture, default-uninstall data/CA retention, and product
  `--purge --yes` certificate + admin-trust + data removal (**PASS=87/0**).
  Physical external-Mac Gatekeeper/signing acceptance remains separate and
  unchecked.

### Gateway root-isolated macOS (automated subset passed; interactive/physical pending)

**Automated root evidence — run `51898438567` (2026-12-26):** GitHub-hosted
ephemeral macOS 26.7.3 ARM64 VM (`RELEASE_ARM64_VMAPPLE`, not a physical Mac),
artifact `gateway-root-validation-51898438567-1` inspected. `CAPABILITY_RESULT:
PASS`; Section A `gateway-launchd-test.sh` `TEST COMPLETE PASS=22 FAIL=0`;
Sections B/C recovery/crash checks all passed; overall `PASS=54 FAIL=0`,
`VALIDATION_RESULT: PASS`; final cleanup state `stopped`, recovery success,
errors empty. First harness attempt run `51897575052` failed in Section B due to
stale owned state consuming the injected env (orchestration issue, fixed in
`88ed0ad`); it is **not** a product failure and rerun `51898438567` passed.
This evidence does not cover physical Macs/phones or promote Gateway Beta.

- [x] launchd automated lifecycle for 2.1.1: bad install rejected/no plist,
  install without autostart, explicit start, repeated start rejected with
  exactly one supervisor, kill -9 sing-box → exited/no auto-restart, explicit
  restart, stop → stopped/no restart, uninstall removed plist/unloaded job,
  forwarding 0/utun6 gone/Mac internet. Evidence: A PASS=22 FAIL=0, run
  `51898438567`.
- [ ] service-mode sleep/wake/Wi-Fi/manual-stop regression (interactive; not
  covered by the ephemeral workflow).
- [ ] Sleep/wake: no stale TUN or pf after wake; state/status accurate
  (interactive; not covered).
- [ ] Wi-Fi switch/IP change: gateway reports stale/unknown and requires explicit
  recovery (no automatic reconfiguration; interactive; not covered).
- [x] Recovery failure is visible/retryable and non-zero; never reports clean
  stopped: injected `PROXYBOT_RECOVERY_FAIL=1` first stop exited 1, state
  `recovery_failed` + injected error + status retry hint, supervisor/sing-box
  gone; retry stop exit 0 → `stopped`/errors empty; repeated stop idempotent.
  Evidence: B, run `51898438567`.
- [x] Crash-after-uninstall with injected recovery failure + retry: kill -9
  supervisor confirmed gone and stale `running`; injected `uninstall-service`
  exited 1, still removed plist/unloaded launchd job and retained
  `recovery_failed`; retry exit 0 and clean state. Evidence: C, run
  `51898438567`.
- [ ] Temporary-prefix uninstall tests and independent real bootout/plist/
  network failure injection beyond the automated crash path.
- [x] Automated isolated recovery check: ProxyBot pf anchors empty, utun6 gone,
  `net.inet.ip.forwarding=0`, Mac HTTPS 200 after retry and after crash/uninstall
  retry. Evidence: B/C, run `51898438567`. Physical-phone network normal is not
  covered.
- [x] Repeated start is rejected/reaches no second supervisor in automated A.
- [ ] Concurrent start stress and real-phone reachability during recovery
  (interactive/not covered).

### Gateway data behavior

- [ ] HTTPS MITM works with trusted CA.
- [ ] HTTP/80 works and remains `identity_source=unknown`.
- [ ] UDP/QUIC/DNS are visibly direct, not falsely captured.
- [ ] Known/unknown device identity semantics preserved; `inferred` not shown as
  confirmed.
- [ ] External metadata spoof from LAN does not establish identity.
- [ ] Per-device routing tested with at least two devices; same-domain concurrent
  requests do not cross.
- [ ] Static metadata/local loopback spoof limitations documented.

## Documentation and support boundary

- [x] README says explicit proxy is Core; Gateway is Beta.
- [x] Legacy pf gateway marked legacy and hidden from help/UI.
- [x] `docs/status.md` reflects verified vs unverified behavior.
- [x] Gateway guide includes start/stop/recovery and known limitations.
- [x] ADR-0010 remains the boundary record.
- [x] ADR-0013/0014 record ingress-connection deferral and distribution/GPL/
  signing boundaries with the 2.1 docs.

## Licensing and dependencies

- [x] ProxyBot release archives do not contain sing-box; package scripts copy
  only the ProxyBot binary/notices and the CI macOS manifest check rejects
  `sing-box` entries (ADR-0014).
- [x] Tested sing-box version/revision/build tags recorded in
  `docs/legal/sing-box.md` as validation evidence; runtime only checks the path
  and runs `sing-box check` (no exact version gate).
- [x] User-supplied dependency documented; missing binary or wrong build/config
  fails clearly.
- [x] `LICENSE` and `THIRD_PARTY.md` included for distributed ProxyBot
  components; `THIRD_PARTY.md` states sing-box is not distributed.
- [ ] If bundling, modifying, linking/embedding or commercially distributing
  sing-box: complete GPL-3.0 source/license/notice/build-info obligations and
  obtain qualified legal review (ADR-0014, `docs/legal/sing-box.md`).
- [ ] Explicit sing-box version/revision/build-tag validation before any bundled
  or modified distribution.

## macOS distribution and signing (open-source community, ADR-0020)

Published 2.0.0, 2.1.1 and 2.2.0 macOS assets and the open-source community release
workflow are **unsigned community artifacts**:

- [x] Release workflow builds checksum-verified macOS arm64/x64 archives:
  published 2.2.0 (`minimal-v2.2.0`, 2026-12-27T13:31:49Z); historical 2.1.1
  hosted CI `51889312128` and release run `51890630390`; historical
  2.0.0 CI `41450530110` / release run `41451429010`; local
  package/checksum/rc-smoke and unsigned release-manifest 7-test regression pass.
- [x] Current support/docs label published 2.0.0/2.1.1/2.2.0 and future community
  artifacts as **unsigned / not Developer ID signed / not notarized** (ADR-0020;
  ADR-0014 GPL boundary retained).
- [x] Apple Developer ID credentials, notarization, stapling and Gatekeeper
  acceptance removed as release blockers and from the release workflow/manifest;
  unsigned-community status reports required and forged signed/notarized claims
  rejected (`test-release-assets-and-signing.sh` PASS=7). **Not required and
  not claimed: Developer ID signing, notarization, stapling, Gatekeeper
  verification.** On arm64 the linker may attach an ad-hoc signature; no
  Apple-signing claim is made.
- [ ] Optional future signed/distribution path (if ever chosen): real Apple
  credentials/tools and clean external Mac Gatekeeper acceptance; not present
  and not a blocker for open-source community distribution.
- [ ] Qualified GPL-3.0/sing-box licensing review completed before
  bundling/modification or commercial distribution (not performed; six
  license-text `UNKNOWN` crates disclosed, not legal clearance).

## Historical 2.0.0 published evidence (not 2.1.1 acceptance)

- Hosted Minimal CLI CI run `41450530110` passed macOS and Windows jobs;
  Windows CI covered package integrity, startup, CA delivery and explicit HTTP
  proxy capture (not physical-device acceptance).
- Tag CI run `41451429358` and tag release run `41451429010` published
  `minimal-v2.0.0`: macOS arm64/x64 tarballs, Windows x64 ZIP and SHA-256 files.
- Windows x64 ZIP and `.sha256` were published in `minimal-v2.0.0`; hosted
  checksum/manifest and smoke checks passed.
- Local 2.0.0 same-version smoke passed 18/18 per `HANDOFF.md`.
- Isolated local macOS ARM64 validation of the published 2.0.0 assets is
  recorded in `docs/status/device-validation-2026-12-25.md` as PARTIAL PASS:
  clean-install/explicit-proxy/uninstall data retention 60/60 and isolated
  0.1.13 → 2.0.0 upgrade 66/66. It used a temporary HOME/data directory and
  loopback ports, made no system trust/proxy changes and did not cover a
  separate external Mac, real phone/remote LAN, system keychain, root/Gateway
  paths or the 2.1.1 release. The later isolated 2.1.1 upgrade, real Mi 10
  explicit-proxy, and hosted clean ARM64/System-keychain run `51904935024`
  records are separate evidence; the hosted VM is not a physical Mac.
- The 2.0.0 lifecycle records include earlier launchd/sleep/Wi-Fi passes; PB-02
  showed the stop/uninstall failure path could still return success, so those
  earlier records are not a 2.1.1 sign-off. The automated noninteractive root
  subset is checked above from run `51898438567`; remaining interactive/
  physical/signing gates stay unchecked.

## MIN-23 / GW-R8 Gateway Release readiness (2026-12-27 historical record; signing gate superseded by ADR-0020)

This section records the Rust-WireGuard-first Gateway Release readiness work on
`main@3562649`. It does **not** modify historical `minimal-v2.0.0`,
`minimal-v2.1.0`, or `minimal-v2.1.1` tags/releases and did not publish a new
release. **Update 2026-12-27 (ADR-0020, open-source community closure):** the
Apple Developer ID/notarization/Gatekeeper gate and BLOCKED signing items in
this historical section are **superseded** — Apple credentials/signing are no
longer release blockers or claimed; the workflow now produces unsigned
community artifacts with unsigned status reports. The audit/licensing/packaging
checks and six `UNKNOWN` license-text disclosures remain current. See the
closure section at the end and the MIN-23 closure report/evidence.

### Licensing, inventory and provenance

- [x] Default release graph audited from the actual `minimal/Cargo.lock`:
      300 locked packages (3 workspace + 297 external); release-target union
      258 (255 external + 3 workspace) via
      `cargo tree --edges normal,build`; 42 lock-only external packages marked
      not in release graph. No GPL/AGPL-only Rust dependency in the release
      graph; `r-efi`/`fiat-crypto` LGPL/BSD alternatives are not release
      reachable; `tun` WTFPL is macOS-target-only. See
      `docs/legal/gateway-dependency-audit.md`.
- [x] Pinned `cargo-deny 0.22.3` gate rerun offline against `deny.toml` and
      RustSec advisory DB `bc59f0e1a3b483937cc168f612e1fee83e0216ec`:
      `advisories ok, licenses ok, sources ok`. The time-boxed
      `RUSTSEC-2026-0620` ignore remains with expiry 2027-06-30.
- [x] Deterministic `minimal/THIRD_PARTY_INVENTORY.json`,
      `minimal/THIRD_PARTY_SBOM.cdx.json` (CycloneDX 1.5) and
      `minimal/THIRD_PARTY_LICENSES.md` generated from the lock; 249 of 255
      release-graph external crates have bundled license/notice files (458
      files) and 6 are explicitly marked `UNKNOWN` (no invented text):
      `alloc-stdlib 0.2.4/0.3.0`, `asn1-rs-impl 0.2.0`, `boringtun 0.7.1`,
      `ioctl-sys 0.6.0`, `tun 0.5.5`.
- [x] Archives include `LICENSE`, `THIRD_PARTY.md`, the generated inventory,
      SBOM and license-text bundle (and `uninstall.sh` on macOS); CI and the
      release manifest both reject sing-box/GPL archive entries. No sing-box
      binary/source is bundled, linked or redistributed; external SingBox Beta
      compatibility GPL-3.0 boundary is unchanged.
- [x] Package/installer propagation tested locally: `sh minimal/package.sh`,
      archive manifest/checksum checks and install/uninstall propagation of
      the new notice files (see MIN-23 report evidence). Windows package script
      includes the same files; Windows CI archive check updated.
- [x] Release workflow publish job generates `release-manifest.json` mapping
      source tag/version/full commit, artifact sizes/SHA-256, license/SBOM/
      notice digests and macOS signing reports; it verifies `.sha256` sidecars,
      required archive entries, forbidden sing-box entries and signing report
      fields, failing the job on mismatch. Trial builds remain read-only,
      unsigned workflow artifacts (not a Release).
- [x] Historical tags/releases (`minimal-v2.1.1` and earlier) unchanged; no tag
      or GitHub Release created by MIN-23.
- [ ] Qualified legal review of the final artifact and the 6 `UNKNOWN`
      license-text packages before external/commercial distribution — not
      performed; `UNKNOWN`/not passed.

### macOS signing, notarization and Gatekeeper (historical; superseded by ADR-0020)

The 2026-12-27 MIN-23 record originally added an Apple Developer ID/hardened
runtime/notarization/Gatekeeper CI gate with credential names only and local
fake-tool dry-runs; no real Apple credentials, signature, notarization or
Gatekeeper receipt existed. Under the owner's open-source community decision
(ADR-0020), that gate is **removed as a requirement and from the release
workflow**. Community artifacts are explicitly **unsigned / not Developer ID
signed / not notarized**; the release workflow performs no Apple signing or
ad-hoc signing step. On arm64, the Rust linker may attach an ad-hoc linker
signature, which is not Apple signing/notarization/Gatekeeper acceptance.
Gatekeeper may warn or block downloads; no clean-external-Mac acceptance is
claimed. The no-sing-box/GPL boundary and the 6 `UNKNOWN` license-text gaps
remain; qualified legal review is not performed or claimed.

## MIN-24 / GW-R9 acceptance matrix and automated evidence (2026-12-27, not a Release)

Baseline: `main@02f9467f5809ca566b396f11c9e58f54aa9bec44`; worktree
`dsh/pb2-gw-r9-acceptance`; ProxyBot 2.1.1; macOS 27.3.1 arm64; rustc/cargo
1.100.1; local release binary SHA-256
`af102573bf6cdc750b72b91fbd13c883586542e593707ead97a845627da7f3ad`.

- [x] **Matrix (R9-A):** machine-readable
      `docs/status/evidence/min24/acceptance-matrix.json` and human
      `docs/gateway-release-acceptance-matrix.md` map R1–R12, MIN-15..29,
      MIN-23/MIN-25/MIN-26 and R10a/b/c with automated contract, local release
      smoke, physical status, commands, version/commit, evidence paths and
      gaps. Overall status is **NOT_RELEASE**.
- [x] **Crates/engine automated gate on main@02f9467 (R9-B):**
      `cargo test --locked --manifest-path crates/Cargo.toml` exit 0 — core
      3+18, engine unit 174 passed/6 ignored, engine integration suites
      passed; gateway runtime/compat/lease contracts exit 0 (runtime 3, compat
      1, lease 1 + helper ignored). Evidence:
      `docs/status/evidence/min24/crates-test.txt`,
      `gateway-contracts-test.txt`.
- [x] **Minimal/release automated gate:** `cargo test --locked --manifest-path
      minimal/Cargo.toml` exit 0 — main 43 passed + `tests/min39_profile` 8
      passed; `cargo build --release --locked --manifest-path
      minimal/Cargo.toml` exit 0.
- [x] **Local release/loopback smokes:** Gateway CLI compat smoke exit 0
      (`MIN29_GATEWAY_COMPAT_SMOKE_PASS`, 58 PASS); MIN-49 CLI smoke exit 0
      (`MIN49_GATEWAY_CLI_SMOKE_PASS`, 27 PASS); Lite runtime smoke exit 0
      (`LITE_RUNTIME_SMOKE_PASS`, 27 PASS); `sh minimal/rc-smoke-test.sh` exit
      0 (`SMOKE RESULT: PASS (PASS=25 FAIL=0)`, controlled loopback ports
      18088/18089/18899/18090). Evidence:
      `docs/status/evidence/min24/`.
- [x] **Supporting gates:** pinned cargo-deny 0.22.3 `advisories ok, licenses
      ok, sources ok`; deterministic license inventory/SBOM check OK
      (`locked=300 external=297 release_union=258 release_external=255
      missing_text=6`); MIN-23 release-assets/signing fake-tool regression
      PASS=9; Node UI regression 9 passed. No capture bodies, private keys,
      tokens or sensitive logs committed; evidence has `MANIFEST.sha256`.
- [x] **Device capability probe (R9-C) executed, result BLOCKED:** `adb
      devices -l` returned an empty attached-device list; `xcrun devicectl` is
      unavailable; no iPhone/USB phone was observed; no `/Applications`
      WireGuard/Tailscale/Tunnelblick/OpenVPN app and no `wg` CLI. No unknown
      software installed; no phone/desktop network/VPN/proxy/CA settings
      changed. Evidence: `docs/status/evidence/min24/device-probe.txt`.
- [ ] **R9-D physical matrix — BLOCKED/UNEXECUTED:** physical iPhone,
      physical Android and standard desktop WireGuard client are all
      unavailable. Every check in `physical-matrix.json`
      (`first_unpinned_https_decrypt_capture`, `ipv4_capture`, `ipv6_policy`,
      `udp_quic_policy`, `disconnect_reconnect`, `host_ip_network_change`,
      `stop_restart`, `delete_device_cleanup`, `failure_recovery`) is
      **BLOCKED**; no physical Gateway/WireGuard acceptance is claimed.
- [ ] **Prior records not accepted as Gateway physical evidence:** Xiaomi Mi
      10 Android 13 is explicit-LAN-proxy only (not Gateway/WireGuard);
      hosted ephemeral macOS VM root run is not a physical Mac; R10b loopback
      soak is not a physical client.
- [ ] **MIN-24 Done gate:** only after all P0/physical gates pass; this matrix
      and automated evidence do not satisfy them. No MIN-26 GA/default switch
      (`LEGACY_DEFAULT_TRANSPORT=SingBox`, `gateway start` default remains
      SingBox Beta compatibility) and no formal Release is declared.
- [x] **Inherited MIN-23 Apple signing gate superseded by ADR-0020:** unsigned
      community policy; no Apple credentials/signing/notarization/Gatekeeper
      claim. Qualified legal review of the 6 `UNKNOWN` license-text packages is
      still not performed/claimed (engineering notice bundle, not legal advice).
- [x] **Recommended MIN-24 state:** Canceled / non-blocking for open-source
      community Preview (evidence retained; physical matrix BLOCKED/UNEXECUTED;
      no physical acceptance; future GA claim must complete it).

See `docs/status/2026-12-27-min24-gw-r9-acceptance-matrix.md` and
`docs/gateway-release-acceptance-matrix.md`.

## Desktop open-source community Preview (MIN-38 D6-L)

This section supplements the existing Desktop Preview contract for the
project-owner decision that the current Desktop community edition is open
source, downloadable/installable/usable, and distributed as an **unsigned
Preview**. It is **not** submitted to the App Store; Apple Developer ID,
notarization, stapler, Gatekeeper acceptance or Apple-trust claims are not
community-edition close prerequisites and are not claimed. The strict/commercial
`--require-clear` mode and the optional D6-K stable signed dry-run remain
separate and unchanged.

- [x] **Tag/version/commit:** annotated `desktop-vX.Y.Z-preview.N` tag points at
  the validated commit; version matches `desktop/Cargo.toml`/`Cargo.lock`;
  publish re-checks the tag/commit. No stable/GA tag, no Release move.
  `desktop-v0.0.2-preview.2` was published by run `53102427158` from commit
  `b2e2b32`; its archive SHA-256 is
  `673a0ac1849d4ac950b010ff20a49c043dd887474ff448ca2b8d4830a070f69c`
  and it bundles Lite 2.3.0. The prior
  `desktop-v0.0.2-preview.1` was approved by the owner, annotated on commit
  `3cb4e40`, accepted by GitHub Actions run `52921276279`, and published only
  by the CI-only workflow as an unsigned prerelease. Its archive SHA-256 is
  `f41eacd3…87cb`; all 437 manifest files matched. The published
  `desktop-v0.0.1-preview.5` remains immutable as the real `0.0.1` → `0.0.2`
  upgrade baseline.
- [ ] **Mode selection:** strict/commercial invocation uses
  `desktop_release_inventory.py --require-clear` with no community policy and
  still fails closed while `rune-a11y` is UNKNOWN. Community Preview uses
  `--require-clear --community-release-policy
  .github/scripts/desktop_community_release_policy.json` plus
  `desktop_community_release_policy.py validate-policy` and `verify-artifact`.
  The policy is the owner-approved, hash-pinned policy; missing/tampered/wrong-
  version policy fails closed.
- [ ] **UNKNOWN not rewritten:** `rune-a11y@0.0.1` remains `license=UNKNOWN` /
  `licenseStatus=unknown`, `clear_for_release=false`, and remains listed in
  inventory/SBOM UNKNOWN state. No combined SPDX expression or legal conclusion
  is invented; strict `--require-clear` still fails on it.
- [ ] **Notice-preserved community bundle:** preview archive includes and the
  policy verifier confirms the verified AccessKit MIT/Apache/Chromium texts,
  kurbo 0.8.3 MIT/Apache texts, `RUNE-A11Y-THIRD_PARTY_NOTICES.md`, Rune root
  license/notices/font/SVG copies, registry notices/license texts,
  `THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json`,
  `THIRD_PARTY_NOTICES.md`, `THIRD_PARTY_LICENSES.md`, `LICENSE` and
  `RELEASE-STATUS.txt` (with hashes and SBOM UNKNOWN state verified).
- [ ] **Workflow safety:** Preview workflow contains no Apple `secrets.`, no
  signing/notarization tools, runs `--require-clear` + explicit community policy
  in supply-chain/build, verifies unsigned labels and community notice policy on
  the packaged archive before publish, publishes only a prerelease with
  unsigned/not-notarized/not-App-Store/no-Apple-trust wording, never publishes
  stable/GA and never overwrites Lite assets. D6-K stable signing scripts/workflow
  remain fail-closed.
- [ ] **User docs:** `desktop/README.md` and `docs/desktop-release-notes.md`
  document download, SHA-256 verification, extraction/install, Gatekeeper
  first-launch limitation, removal, build-from-source alternative, the
  notice/license policy and the no-App-Store/no-Apple-trust limitations.
- [ ] **Verification/evidence:** contract tests cover strict gate unchanged,
  community policy missing/tampered/wrong version, UNKNOWN not rewritten,
  required texts/hashes, unsigned/signed/stable negative labels and workflow
  no-secrets/no-stable assertions; regenerated inventory/SBOM/notices/MANIFEST
  and D6-L report/evidence are recorded. This is an engineering notice bundle,
  not legal advice or legal clearance.
- [ ] **Not claimed:** no App Store submission/approval, no Apple signing/
  notarization/Gatekeeper trust, no stable/GA, no Windows Preview artifact, no
  physical-device validation; no tag or Release is created by this checklist
  update itself.
## MIN-53 — Bundled Gateway CLI sidecar

- [x] **Sidecar build:** Preview workflow builds the arm64 minimal CLI
  (`minimal/Cargo.toml`, `--target-dir desktop/target`) and passes
  `desktop/target/aarch64-apple-darwin/release/proxybot` to the packager. The
  secret-free fetch prefetches both desktop and minimal locked inputs; cache key
  covers both lockfiles.
- [x] **Bundle/archive/manifest:** `ProxyBot.app/Contents/Resources/bin/proxybot`
  is required; tar mode is `0755`; manifest `bundle.gatewayHostProgram` records
  path/kind (`bundled-lite-cli-sidecar`), bytes, SHA-256 and executable=true;
  the sidecar is in `files`, the ad-hoc bundle signature (tampered sidecar
  fails `codesign --verify --deep --strict`) and community policy verification.
  Production packaging requires an explicit arm64 sidecar; the synthetic
  contract-test fixture is allowed only in fake mode.
- [x] **Resolver:** usable `PROXYBOT_GATEWAY_HOST_PROGRAM` override wins,
  otherwise the current bundle's `Resources/bin/proxybot`; a development build
  without either returns the diagnostic host-not-configured error. Unit tests
  cover env/bundled priority and invalid/missing/non-executable fallbacks.
- [x] **Negative tests:** missing/non-executable/x86_64/hash/bytes/kind/
  metadata/files-record sidecar mutations are rejected by both packager verify
  and community policy; production verify/policy reject the test fixture;
  workflow assertions cover minimal build, sidecar path/arg, fetch and cache
  key.
- [x] **Real packaged arm64 App (LaunchServices, no host env):** WireGuard RC
  opt-in Start returns a real `started:` outcome and daemon command using the
  bundled App sidecar; Stop returns `stopped: already_stopped=false` and removes
  daemon state/handoff key and frees UDP. App exit releases profile lease and
  loopback ports. The detached daemon persists after the Start App exits by
  design; final Stop run leaves no daemon/app. No-peer returns the real
  peer-state error with Setup guidance. SingBox Beta non-root/no external
  sing-box returns the concise root/external-sing-box hint, not host-not-
  configured; no root/TUN/pf/sing-box/self-elevation claim.
- [x] **Evidence/docs:** Desktop release notes/README/contract/checklist and
  MIN-53 report/evidence under `docs/status/evidence/min53/` record commands,
  archive/sidecar hashes, reviews, tests and non-claims. Contract PASS=34,
  desktop tests 42+4, clippy/fmt and minimal arm64 check PASS. No tag, Release,
  push, Linear or main change; published `preview.3` predates this fix and a
  new Preview build/release is a separate owner step.
- [ ] **Not claimed:** Developer ID signing/notarization/Gatekeeper/Apple trust,
  stable/GA, App Store, Windows Preview artifact, root TUN/pf/SingBox
  end-to-end, physical-device validation, or `rune-a11y` license clearance.

## Gateway open-source closure (MIN-23 / MIN-24 / MIN-26 / MIN-15, 2026-12-27)

Policy and evidence: ADR-0020, `docs/status/2026-12-27-gateway-opensource-closure.md`,
`docs/status/evidence/gateway-opensource-closure/` (MANIFEST.sha256).

- [x] **MIN-23 closure (engineering, open-source scope):** release archives
  contain `proxybot`, `LICENSE`, `THIRD_PARTY.md`, inventory/SBOM/license texts
  and `uninstall.sh`; checksum verified; no sing-box/GPL entry; inventory
  deterministic (`LICENSE_INVENTORY_CHECK: OK`, 300 locked/258 release-graph/255
  external release, 6 license-text UNKNOWN preserved); cargo-deny advisories/
  licenses/sources ok; package/rc-smoke/release-manifest tests pass; unsigned
  community workflow has no Apple secrets/signing gate and rejects forged signed
  claims. Recommended Linear state: **Done** (not legal clearance; six UNKNOWN
  texts disclosed, no Apple signing claim).
- [x] **MIN-26 decision:** Gateway remains **Beta**; WireGuard **RC opt-in**
  (`--transport wireguard`); legacy default remains **SingBox Beta
  compatibility**; explicit `--transport singbox` fallback/rollback; no GA,
  default switch or stable release. Recommended Linear state: **Done** (explicit
  product decision, not GA completion).
- [x] **MIN-24 boundary:** automated/local/hosted evidence retained; full
  physical iPhone/Android/desktop WireGuard matrix remains
  BLOCKED/UNEXECUTED and no physical acceptance is claimed. Under community
  Preview scope recommended Linear state: **Canceled / non-blocking** (evidence
  retained; future GA claim must complete matrix).
- [x] **MIN-15 cleanup:** MIN-23 unsigned closure + MIN-26 Beta/RC decision
  remove the "must switch to GA" umbrella expectation; no open parent requiring
  GA remains. Recommended Linear state: **Done** for community-release closure
  (or Canceled as retired GA-umbrella tracking) by supervisor.
- [x] Published `minimal-v2.2.0` (2026-12-27) now provides unsigned community
  assets including the Rust WireGuard Gateway RC; historical 2.1.1 predates it.
  Future owner/supervisor action only: publish a new unsigned community
  tag/Release for future code changes; complete physical matrix before any GA
  claim; qualified legal review
  before bundling/modifying/commercial GPL distribution.
