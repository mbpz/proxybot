# Gateway/ProxyBot release checklist

The prepared 2.0.1 candidate was never tagged or published and is superseded by
2.1.1; its historical record is `docs/status/2026-12-25-release-2.0.1.md`.
The pushed `minimal-v2.1.0` tag is preserved but produced no GitHub Release:
release run `51887485377` passed validate/Windows x64/macOS x64, while the arm64
`macos-14` build was cancelled twice before runner allocation and publish was
skipped. This checklist covers the published 2.1.1 release (the pushed 2.1.0 tag remains
unreleased). 2.1.1 is the current published release; 2.0.0 remains previously
published.

Gateway is Beta. The items below are the evidence/release gates, not a wish
list; normally every blocking gate must pass before a general-availability
release. Evidence levels are kept separate: published assets, hosted CI results,
local verification, and physical-device/root-isolated acceptance. **CI is not
physical-device evidence.** Items checked below as local verification do not
sign off hosted CI, root-isolated macOS, or device acceptance.

**2.1.1 release decision (2026-12-26, maintainer/supervisor):** maintainer and
supervisor authorized publishing 2.1.1 with the limitations disclosed
in the release notes and docs, and 2.1.1 is now published. The non-interactive
root macOS subset is recorded below from hosted run `51898438567`. The external
clean ARM64 published-install and macOS System-keychain trust path is recorded
below from hosted VM run `51904935024` (**PASS=87/0**, not a physical Mac).
Remaining interactive/physical-root Gateway checks, physical-Mac interactive
Gateway acceptance, Windows/Intel physical lanes (Canceled due unavailable
hardware, not passed), and signing/notarization remain **NOT passed and
unchecked**. Physical phone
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

## 2.1.1 remaining gates — NOT complete (publication complete; device/root/signing NOT passed)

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

## macOS distribution and signing

Published 2.0.0 and 2.1.1 macOS assets use the unsigned,
unnotarized workflow:

- [x] Release workflow builds checksum-verified macOS arm64/x64 archives:
  current 2.1.1 hosted CI `51889312128` and release run `51890630390`; historical
  2.0.0 CI `41450530110` / release run `41451429010`.
- [x] Current support/docs label the published 2.0.0 and 2.1.1 macOS
  assets as unsigned and not notarized (ADR-0014, `docs/legal/sing-box.md`).
- [ ] Developer ID Application signing with hardened runtime configured in the
  release workflow for the next release.
- [ ] Notarization and verification (`notarytool`, `codesign`, `spctl`,
  `stapler` as applicable) configured and verified in CI.
- [ ] Gatekeeper install/launch verified on a clean external macOS machine;
  support statement updated.
- [ ] Qualified GPL-3.0/sing-box licensing review completed before
  external/commercial distribution or any bundling/modification.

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
