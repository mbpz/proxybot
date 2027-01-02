# Distribution, sing-box GPL-3.0 and macOS signing boundary

This document records engineering facts, current distribution shape and release
gates for ProxyBot. It is **an engineering boundary, not legal advice**. Before
bundling, modifying or commercially distributing ProxyBot with sing-box, have a
qualified open-source licensing professional review the obligations.

## MIN-96 update: Desktop Preview now bundles sing-box (2027-01-01)

The unsigned macOS arm64 Desktop Preview (`desktop/`, `ProxyBot.app`) now
bundles an **unmodified GPL-3.0 sing-box 1.14.4** runtime instead of relying
on an operator-installed binary:

| Fact | Desktop Preview (MIN-96) |
| --- | --- |
| Bundle location | `ProxyBot.app/Contents/Resources/bin/sing-box` |
| Pin | upstream tag `v1.14.4`, commit `c005f35300ce76427dc285481ec5695f5b179cd2`, Go `1.26.10`, tags `with_gvisor,with_quic` |
| Build | built from the pinned upstream source in GitHub Actions (`.github/workflows/desktop-preview-release.yml`); no ProxyBot patches |
| Runtime version/integrity check | enforced before Gateway start by `desktop/src/bundled_runtime.rs`: presence, executable mode, arm64 Mach-O, exact SHA-256/bytes, `sing-box version` version/revision/build tags, GPL license text + source offer existence; failure = “安装不完整，需要修复安装” |
| License materials in bundle | `Contents/Resources/licenses/SING-BOX-GPL-3.0.txt`, `SING-BOX-NOTICES.md`, `SING-BOX-SOURCE-OFFER.md`; `runtime/bundled-runtime.manifest.json` records version/arch/sha256/license |
| Corresponding source | `sing-box-1.14.4-source.tar.gz` (complete upstream source at the pinned commit) published next to the Preview archive and hashed in `release-manifest.json` under `bundle.bundledRuntime.sourceArchive` |
| Release manifest | `bundle.bundledRuntime` records component version/revision/buildTags/arch/sha256/bytes/license plus source archive name/sha256/bytes/kind and source offer; packager/verifier fail closed when any component, manifest, license or source material is missing |
| Lite (`minimal/`) | **unchanged**: no sing-box binary/source bundled; operator still supplies it for Beta compatibility |
| Windows Desktop | no Windows Preview artifact is produced; no sing-box binary is distributed for Windows |

**Legal status: BLOCKED / not clearance.** The engineering obligations above
(license text, notices, exact pin/checksums, corresponding source published with
the artifact) are prepared, but qualified open-source counsel review of the
GPL-3.0 distribution path (separate-process/aggregation analysis,
corresponding-source delivery mechanism, commercial/external distribution) has
**not** been completed. No statement in README/UI/release notes may claim legal
clearance or GPL compliance sign-off. CI building the sing-box binary/source
archive and a real packaged-app acceptance are also unverified in the local
worktree that added this (see `docs/desktop-release-contract.md`).

## Current distribution facts (verified in repository; updated 2026-12-27 for MIN-23)

| Item | Value |
| --- | --- |
| ProxyBot license | MIT (`LICENSE`) |
| sing-box license | GPL-3.0 |
| sing-box distribution in ProxyBot Beta | Lite `minimal/` Beta: **not bundled, not in repository or release archives**; Desktop Preview (MIN-96, macOS arm64): **bundled** at `ProxyBot.app/Contents/Resources/bin/sing-box` (see MIN-96 section above) |
| Integration | separate process; ProxyBot generates JSON config and runs `sing-box check` / `sing-box run` |
| Modifications | none made by ProxyBot; upstream source unmodified |
| Tested validation baseline | sing-box v1.14.4, revision `c005f35300ce76427dc285481ec5695f5b179cd2`, Go 1.26.10, tags include `with_gvisor`, `with_quic` (from earlier validation record) |
| Runtime version check | Lite: **not enforced** (path check + `sing-box check -c <config>` only); Desktop Preview: enforced before start (`sing-box version` version/revision/build tags + SHA-256/arch/license checks in `bundled_runtime.rs`) |
| Where binary comes from | Lite: operator supplies via `--singbox`, `PROXYBOT_SINGBOX_BIN`, known paths or `PATH`; Desktop Preview: bundled only (`Contents/Resources/bin/sing-box`); ordinary Desktop path does not read `PROXYBOT_SINGBOX_*`/`PATH` |
| macOS code signing | **unsigned open-source community policy (ADR-0020)**: no Developer ID signing, no notarization, no stapling, no Gatekeeper verification required or claimed; published 2.0.0/2.1.1/2.2.0 community artifacts are labeled unsigned / not Developer ID signed / not notarized (arm64 Rust linker may attach an ad-hoc linker signature; not Apple signing) |
| Windows code signing | no Authenticode step in packaging/release workflow (`unsigned` in the release manifest) |
| Rust release artifact | Rust-native WireGuard-first Gateway path is compiled in; no sing-box binary/source is bundled, linked or redistributed. Legacy `gateway start` default selection remains SingBox Beta compatibility under the MIN-26 decision (ADR-0020: no default switch); WireGuard is explicit `--transport wireguard` |

### Repository evidence

- `minimal/THIRD_PARTY.md:3-14` — ProxyBot is MIT; Gateway Beta does not bundle
  sing-box; operator installs it separately; tested v1.14.4 with `with_gvisor`.
- Packaging contains only ProxyBot's binary and notices/inventory:
  - `minimal/package.sh` (macOS): `proxybot`, `LICENSE`, `THIRD_PARTY.md`,
    `THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json`,
    `THIRD_PARTY_LICENSES.md`, `uninstall.sh` + SHA-256.
  - `minimal/package.ps1` (Windows): `proxybot.exe`, `LICENSE`,
    `THIRD_PARTY.md`, the inventory/SBOM/license files + SHA-256.
  - `.github/workflows/minimal-release.yml` build jobs package/upload those
    same archives; `publish` generates `release-manifest.json` recording
    source tag/commit and checksums/signing/license digests.
  - `.github/workflows/minimal-ci.yml` checks the macOS/Windows archive
    manifests and rejects any entry matching `sing-box`.
  - `minimal/install.sh` downloads/extracts only the ProxyBot archive and
    checksum; its final hint still tells the operator to install sing-box
    separately for the Beta compatibility path.
  - `git ls-files` shows no sing-box binary or vendored source in the repository
    (only ProxyBot config/examples/docs). The generated
    `minimal/THIRD_PARTY_LICENSES.md` mentions sing-box only as a notice and
    is not a bundled binary.
- Config generation and process invocation:
  - `minimal/src/singbox_config.rs:133-203` builds JSON headers/outbounds/rules;
    `:226-234` routes TCP/80 to the transparent adapter and TCP/443 to the `mitm`
    outbound; `:240-254` builds the TUN config.
  - `minimal/src/gateway_run.rs:191-216` discovers the operator-supplied binary;
    `:493-503` runs `sing-box check -c <config>`; `:505-520` spawns
    `sing-box run -c <config>`.
  - `minimal/src/launchd.rs:134-152` accepts an explicit/env/known-path sing-box
    binary for the service plist.
- macOS signing/notarization configuration (updated by ADR-0020 open-source community decision, 2026-12-27):
  - The minimal CLI is distributed as a standalone tarball binary, not a
    signed `.app`/DMG bundle; no entitlements file is committed.
  - `.github/workflows/minimal-release.yml` no longer references Apple
    credentials or signing/notarization tools and does **not** require
    Developer ID Application signing, hardened runtime, notarization, stapling
    or Gatekeeper verification. It records an unsigned-community status report
    per macOS target (`status=unsigned-community-not-notarized`,
    `developerIdSigned=false`, `notarized=false`, `gatekeeperVerified=false`),
    and `generate-release-manifest.py` requires those reports while rejecting
    forged signed/notarized claims.
  - Published 2.0.0/2.1.1/2.2.0 community artifacts are
    **unsigned / not Developer ID signed / not notarized**. On arm64 macOS the
    Rust linker may embed an ad-hoc linker signature (`adhoc,linker-signed`);
    that is a toolchain artifact, not Apple signing, not notarization and not
    Gatekeeper acceptance. No Apple-signed/notarized/Gatekeeper-verified release
    exists or is claimed.
  - `.github/scripts/macos-signing-preflight.sh` and
    `.github/scripts/macos-sign-and-notarize.sh` remain optional legacy helpers
    for a future explicit signed-distribution decision; they are not used by
    the release workflow and no real signature/notarization receipt is claimed.
  - ADR-0006 recorded a signed/notarized contract for the former Tauri desktop;
    ADR-0012 moved the active product to the minimal CLI; ADR-0014 records the
    GPL/not-legal-advice boundary; ADR-0020 supersedes the Apple signing gate
    for open-source community distribution (no App Store).

## Current Beta posture (satisfied vs open)

Satisfied engineering posture for the current user-supplied Beta:

- [x] ProxyBot's release archives and installer do not include sing-box, its
  source or its binaries; CI asserts the macOS manifest has no sing-box entry.
- [x] ProxyBot does not claim sing-box is MIT-licensed; `THIRD_PARTY.md` and the
  legal/README docs state sing-box is GPL-3.0 and user-supplied.
- [x] Integration is a separate process with generated JSON config; no sing-box
  source modifications exist in this repository.
- [x] The tested version/revision/build tags are recorded in this document and
  `minimal/THIRD_PARTY.md` as validation evidence.

Open facts/limits (not legal conclusions):

- [ ] Exact sing-box version/revision/build-tag validation is **not enforced**
  by runtime code; only path existence and `sing-box check` are checked. A
  different compatible/incompatible build may be accepted until config/runtime
  failure. If bundling or supporting commercial distributions, enforce and
  record the exact version/build manifest and fail clearly on mismatch.
- [ ] The operator supplies sing-box and is responsible for compliance with its
  license for their copy; ProxyBot's archive does not distribute sing-box.
  Whether the separate-process/config interaction creates any obligation for
  ProxyBot's own distribution is an engineering assessment that should be
  confirmed by counsel before commercial/external distribution.
- [ ] No qualified legal review has been completed for bundling, modification or
  commercial distribution.

### Desktop Preview bundled posture (MIN-96, engineering facts)

- [x] `desktop/runtime/bundled-runtime.pin.json` pins sing-box `1.14.4`,
  tag `v1.14.4`, commit `c005f35300ce76427dc285481ec5695f5b179cd2`,
  Go `1.26.10`, tags `with_gvisor,with_quic`, license `GPL-3.0-only`, bundle
  paths and source archive name.
- [x] `desktop/scripts/check_bundled_runtime.py` validates built arm64 binaries
  (Mach-O header, executable bit, version/revision/build tags via
  `sing-box version`, SHA-256/bytes) and generates the embedded
  `runtime/bundled-runtime.manifest.json`.
- [x] `desktop/src/bundled_runtime.rs` validates the packaged manifest and
  components before Gateway start, including license text/source offer
  presence; failures map to “安装不完整，需要修复安装”.
- [x] `.github/scripts/desktop_release_package.py` requires and verifies the
  sing-box runtime, runtime manifest, GPL license/notice/source-offer files
  and the pinned corresponding-source tarball; missing/tampered components
  fail packaging/verify. `release-manifest.json` records component
  version/arch/sha256/bytes/license and source archive hash/bytes.
- [x] Corresponding source archive (`sing-box-1.14.4-source.tar.gz`) is
  published next to the app archive (never inside it) and hashed in
  `release-manifest.json`; the GPL-3.0 text, notices index and source offer
  are inside `ProxyBot.app/Contents/Resources/licenses/` and at the release
  root.
- [ ] CI actually building the pinned sing-box binary/source archive and
  passing the new packaging gates: **UNVERIFIED locally** (no release build
  locally; the workflow step is added but not executed in this worktree).
- [ ] Real packaged-app acceptance of a CI-built artifact containing sing-box:
  **BLOCKED / not run** in this worktree.
- [ ] Qualified legal review of the GPL-3.0 distribution path: **BLOCKED**.

## Future trigger conditions and obligations

| Trigger | Engineering obligations to prepare/review | Version/build validation | Current status |
| --- | --- | --- | --- |
| **Bundle or redistribute sing-box** (archive, installer, container, GUI bundle, sidecar) | Include GPL-3.0 license text and copyright notices; provide corresponding source or valid written offer for the exact binary and build scripts/patches where required; preserve notices in docs/UI; if a covered user product is distributed, consider installation information requirements; no additional restrictions on GPL-covered code; legal review before release | Pin exact version/revision/build tags/checksum; verify bundled binary identity and `with_gvisor`; publish source/build manifest/SBOM as appropriate | **Triggered for Desktop Preview (MIN-96, unsigned macOS arm64)**: engineering materials prepared, legal review **BLOCKED**; Lite remains not bundled |
| **Modify, patch or fork sing-box** (including custom outbound/plugin for ingress identity) | Publish modified source under GPL-3.0, patches/build instructions and attribution; track upstream diff and version; preserve notices; legal review before sharing binary | Record base revision + patch set + build tags; verify at release/startup; reject unexpected builds | Not triggered; no modifications |
| **Link/embed/integrate as library or plugin** | May change legal analysis and build compatibility; obtain legal review before implementation/release; if binaries/source are distributed, apply GPL-3.0 source/notice obligations | Pin compatible versions and API/build tags; test version compatibility in CI | Not triggered (MIN-13 adapter deferred) |
| **Commercial sales or external distribution of binaries** | Charging fees does not remove GPL obligations for distributed GPL-covered code; include license/notices/source offer where required; do not add restrictions on GPL source; review warranty/indemnity/export/trademark and support statements with counsel; keep MIT license/notices for ProxyBot | Publish exact version/build/checksums and verify at release; maintain reproducible build/version manifest | Not triggered; legal review not done |
| **Network/hosted service only (no binary distribution)** | GPL-3.0 is not AGPL; assess with counsel whether any distribution occurs if customers can download binaries or assets; keep current notices accurate | Record deployed version if bundled/modified | Not applicable to current local-only architecture; ask counsel before service distribution |

### GPL-3.0 engineering checklist if triggered

The following is a preparation checklist, not a legal conclusion; confirm exact
requirements with qualified counsel:

1. License text and copyright/attribution notices accompany the distribution,
   and are also reachable from docs/UI where appropriate.
2. Corresponding source for the exact GPL-covered binaries (including
   modifications, build scripts and any patches needed to build them) is
   provided or covered by a valid written offer, with a clear written record of
   which artifacts it covers.
3. No additional restrictions are placed on copying/redistribution/modification
   of the GPL-covered component; support/paid terms do not override it.
4. Installation information obligations are considered if a covered user product
   is distributed.
5. Exact version, revision, build tags (for example `with_gvisor`), checksums,
   modification list and upstream source URL are recorded in the release
   manifest and validated before launch/release.
6. Commercial/external release receives qualified legal review before
   publication; the review result and any required notices are recorded in the
   release checklist.

## sing-box version validation requirements

Current implementation (Beta):

- resolves an operator-supplied binary path (`gateway_run.rs:191-216`,
  `launchd.rs:134-152`);
- runs `sing-box check -c <config>` and fails startup if config check fails
  (`gateway_run.rs:493-503`);
- runs the binary as a child process (`:505-520`) and logs stdout/stderr.
- It does **not** check `sing-box version`, revision, or build tags.

Desktop Preview (MIN-96) adds a stricter bundled path:

- resolves only `ProxyBot.app/Contents/Resources/bin/sing-box` through
  `desktop/src/bundled_runtime.rs` (ordinary path never reads
  `PROXYBOT_SINGBOX_*`, `PATH` or known external locations);
- validates the embedded runtime manifest, arm64 Mach-O, executable mode,
  exact SHA-256/bytes, `sing-box version` version/revision and required
  `Tags:` (`with_gvisor`, `with_quic`), plus GPL license text/source-offer
  files, before Gateway start;
- `sing-box check -c <config>` still runs under the Gateway supervisor as
  before; `PROXYBOT_SINGBOX_PROGRAM` is not read on the ordinary Desktop path
  (explicit `RuntimeOverrides` exist only for test fake backends).

Documented baseline: v1.14.4, revision
`c005f35300ce76427dc285481ec5695f5b179cd2`, Go 1.26.10, tags include
`with_gvisor` and `with_quic` (see `minimal/THIRD_PARTY.md:8-10`). If the binary
was built without `with_gvisor`, the gateway fails at startup with
`gVisor is not included in this build`; this is a runtime symptom, not an
explicit version gate.

Before bundling, modifying, or offering commercial/external support:

- pin and publish the exact version/revision/build tags and checksum;
- validate version/build compatibility explicitly before spawning (or verify
  the bundled artifact in release CI) and fail with an actionable diagnostic;
- keep compatibility tests and a documented supported-version range.

## macOS signing, notarization and Gatekeeper boundary

### Current facts

- The active minimal release workflow builds a raw macOS release binary,
  archives it with notices/inventory/SBOM/license texts, and publishes SHA-256
  checksums plus a release manifest. Published macOS 2.0.0 and 2.1.1 assets
  were produced by the earlier unsigned workflow. Treat them as
  checksum-verified but **unsigned and not notarized**.
- Under ADR-0020 (open-source community policy, 2026-12-27), the tag release
  workflow no longer requires or references Apple Developer ID credentials or
  signing/notarization tools; it produces unsigned community artifacts with
  unsigned status reports. The legacy preflight/signing scripts remain optional
  history only. No Apple-signed/notarized/Gatekeeper-verified release exists or
  is claimed; arm64 linker ad-hoc signature is disclosed as non-Apple toolchain
  behavior, not signing.
- A raw Mach-O CLI in a tar.gz has no `.app`/DMG/pkg bundle to staple; the
  signing report records `stapling: not_applicable_raw_binary`, not a stapler
  receipt. A future bundle/DMG/pkg flow must add `stapler validate` and
  validate its own artifact. Apple's acceptance of a zip containing a bare
  Mach-O CLI for notarization is `UNKNOWN` until a credentialed real run; the
  fake-tool dry-run does not prove that.
- There is no `.app` or DMG bundle; the artifact is a CLI binary in a tarball.
  Windows packaging also has no Authenticode signing step (release manifest
  records `unsigned`).
- The local dry-run test (`test-release-assets-and-signing.sh`) uses fake tools
  only and never contacts Apple; it is not a real signature, notarization or
  Gatekeeper acceptance receipt. Clean external-Mac Gatekeeper acceptance for
  a signed/notarized artifact remains `UNKNOWN`/unverified.

### Gatekeeper experience (engineering caution, not a guarantee)

- Gatekeeper/quarantine behavior depends on how the archive reaches the Mac,
  whether `com.apple.quarantine` is applied (for example by browser downloads or
  certain GUI tools), and local MDM/security policy. `curl` installs from a
  terminal often do not apply the same quarantine attribute as a browser
  download, so developer experiences can differ from an external Mac.
- Unsigned/unnotarized binaries can be warned about or blocked by Gatekeeper or
  enterprise policy; this repository does not claim universal launch success or
  provide instructions to disable Gatekeeper.
- Current support statements must say community artifacts are unsigned / not
  Developer ID signed / not notarized and that no Apple signing/notarization/
  Gatekeeper acceptance is claimed; arm64 linker ad-hoc signature is disclosed
  as non-Apple toolchain behavior. Gatekeeper may warn or block; no clean
  external-Mac Gatekeeper acceptance is claimed. Do not describe any unsigned
  or local build as a completed signature/notarization/Gatekeeper receipt.

### Optional future Apple signing path (not required for open-source community distribution)

Under ADR-0020 this is **not a release blocker and not claimed**; open-source
community artifacts are distributed unsigned. If the owner later chooses an
Apple-signed distribution (separate product decision):

1. Obtain an Apple Developer ID Application identity (owner/product decision;
   credentials must be stored as CI secrets, never in the repository).
2. Sign the macOS binary (or signed/notarized `.app`/DMG packaging if adopted)
   with hardened runtime and minimal necessary entitlements; the current CLI has
   no entitlements file.
3. Notarize with Apple's notary service and staple/verify as applicable to the
   chosen artifact format; for a standalone CLI tarball, define and document the
   verification path rather than assuming `.app` stapling behavior.
4. Add CI verification on the release artifact:
   `codesign --verify --deep --strict`, `spctl --assess --type execute -vv`
   (for app/bundle or as applicable), and `xcrun stapler validate` for stapled
   artifacts; record results/checksums.
5. Test install/launch on a clean external macOS machine for both browser and
   terminal download paths, then update README/status/release checklist.
6. Decide whether Windows Authenticode signing/SmartScreen experience is needed
   for external commercial distribution.

## Commercial / external distribution boundary

- Selling or charging for ProxyBot does not remove GPL-3.0 obligations attached
  to any sing-box binary or modified source that is distributed. Include the
  required license/notices/source and do not add restrictions on GPL-covered
  code; confirm the combined-work/aggregation analysis with qualified counsel.
- Before commercial/external distribution, record a legal review of GPL-3.0 and
  other dependency obligations, code-signing/notarization status, and the exact
  distributed artifacts. This document does not provide that review and is not
  legal advice.

## Verification commands (repository checks)

```bash
# Lite: repository should not contain or vendor a sing-box binary/source.
# Desktop MIN-96 adds pin/license/notice/source-offer texts and the runtime
# checker only; no sing-box binary or vendored source is committed.
git ls-files | grep -iE 'sing-box|singbox'
# Expected: config/examples/docs plus desktop/licenses/SING-BOX-*,
# desktop/runtime/bundled-runtime.pin.json and
# desktop/scripts/check_bundled_runtime.py.

# Desktop bundled runtime pin and license-material check (no binaries needed):
python3 desktop/scripts/check_bundled_runtime.py pin
# CI-only (requires built arm64 binaries; never local release packaging):
#   python3 desktop/scripts/check_bundled_runtime.py generate \
#     --gateway-host-program <arm64 proxybot sidecar> \
#     --singbox-program <arm64 sing-box built from the pinned source> \
#     --output <bundled-runtime.manifest.json>

# Open-source community policy: release workflow has no Apple signing/notary
# gates or secrets; unsigned-community status reports are required by manifest:
grep -nE 'unsigned-community|secrets\.|Developer ID Application|notarytool' \
  .github/workflows/minimal-release.yml .github/scripts/generate-release-manifest.py

# Optional legacy Apple-signing helpers are not used by the release workflow:
bash .github/scripts/macos-signing-preflight.sh --dry-run
# -> MACOS_SIGNING_STATUS: BLOCKED without local Apple secrets (not a release blocker)

# No codesign/notarytool/stapler/spctl execution is performed by minimal-release.yml:
grep -rnE 'codesign|notarytool|stapler|spctl' .github/workflows/minimal-release.yml || true

# For a built archive (local example):
sh minimal/package.sh
tar -tzf minimal/dist/proxybot-min-*.tar.gz
# Expected entries: proxybot, LICENSE, THIRD_PARTY.md, THIRD_PARTY_INVENTORY.json,
# THIRD_PARTY_SBOM.cdx.json, THIRD_PARTY_LICENSES.md, uninstall.sh (no sing-box).

# Operator-side compatibility check (version not enforced by ProxyBot code):
sing-box version
proxybot gateway start --singbox /path/to/sing-box
```
