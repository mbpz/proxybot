# Distribution, sing-box GPL-3.0 and macOS signing boundary

This document records engineering facts, current distribution shape and release
gates for ProxyBot. It is **an engineering boundary, not legal advice**. Before
bundling, modifying or commercially distributing ProxyBot with sing-box, have a
qualified open-source licensing professional review the obligations.

## Current distribution facts (verified in repository; updated 2026-12-27 for MIN-23)

| Item | Value |
| --- | --- |
| ProxyBot license | MIT (`LICENSE`) |
| sing-box license | GPL-3.0 |
| sing-box distribution in ProxyBot Beta | **not bundled, not in repository or release archives** |
| Integration | separate process; ProxyBot generates JSON config and runs `sing-box check` / `sing-box run` |
| Modifications | none made by ProxyBot; upstream source unmodified |
| Tested validation baseline | sing-box v1.14.4, revision `c005f35300ce76427dc285481ec5695f5b179cd2`, Go 1.26.10, tags include `with_gvisor`, `with_quic` (from earlier validation record) |
| Runtime version check | **not enforced**; gateway checks binary path and runs `sing-box check -c <config>`, then launches; no `sing-box version`/revision/build-tag validation |
| Where binary comes from | operator supplies via `--singbox`, `PROXYBOT_SINGBOX_BIN`, known paths or `PATH` |
| macOS code signing | **not signed / not notarized for published 2.0.0 and 2.1.1**; the next tag release workflow is gated on Developer ID/hardened runtime/notarization secrets, with no credentials configured here (BLOCKED, no signed release exists) |
| Windows code signing | no Authenticode step in packaging/release workflow (`unsigned` in the release manifest) |
| Rust release artifact | Rust-native WireGuard-first Gateway path is compiled in; no sing-box binary/source is bundled, linked or redistributed. Legacy `gateway start` default selection remains SingBox Beta compatibility until MIN-26; WireGuard is explicit `--transport wireguard` |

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
- macOS signing/notarization configuration (MIN-23):
  - The minimal CLI is distributed as a standalone tarball binary, not a signed
    `.app`/DMG bundle; no entitlements file is committed.
  - `.github/workflows/minimal-release.yml` now gates macOS tag builds on
    Developer ID Application credentials from CI secrets only, bound only as
    step-level env on the preflight and sign steps (the build job has no
    job-level secret env; cargo/build.rs/cache/package/upload steps do not
    inherit signing/notary secrets); no literal credential values are
    committed. `.github/scripts/macos-signing-preflight.sh`
    reports `BLOCKED` when the required secret names are absent (the state in
    this environment); `.github/scripts/macos-sign-and-notarize.sh` implements
    hardened runtime signing, `notarytool ... --wait`, and `spctl` verification
    with a non-secret signing report. A raw Mach-O CLI tarball is not staplable
    (`stapling: not_applicable_raw_binary`), and no stapler receipt is claimed.
  - No signed/notarized release has been produced. Published 2.0.0 and 2.1.1
    assets were built by the earlier unsigned workflow and remain unsigned and
    not notarized history. `minimal-trial-build.yml` artifacts remain unsigned
    read-only trial builds, not a signed release.
  - ADR-0006 recorded a signed/notarized contract for the former Tauri desktop;
    ADR-0012 moved the active product to the minimal CLI, and ADR-0014 records
    the unsigned/unnotarized history. MIN-23 adds the workflow configuration and
    dry-run checks only; actual credentials/notarization/Gatekeeper acceptance
    remain blocked.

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

## Future trigger conditions and obligations

| Trigger | Engineering obligations to prepare/review | Version/build validation | Current status |
| --- | --- | --- | --- |
| **Bundle or redistribute sing-box** (archive, installer, container, GUI bundle, sidecar) | Include GPL-3.0 license text and copyright notices; provide corresponding source or valid written offer for the exact binary and build scripts/patches where required; preserve notices in docs/UI; if a covered user product is distributed, consider installation information requirements; no additional restrictions on GPL-covered code; legal review before release | Pin exact version/revision/build tags/checksum; verify bundled binary identity and `with_gvisor`; publish source/build manifest/SBOM as appropriate | Not triggered; not bundled |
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
- The tag release workflow now (MIN-23) requires Developer ID Application
  credentials from CI secrets only, bound only as step-level env on the
  preflight and sign steps (no build job-level secret env; cargo/build.rs/
  package/upload steps do not inherit them); `.github/scripts/macos-signing-preflight.sh`
  reports `BLOCKED` without them, and `.github/scripts/macos-sign-and-notarize.sh`
  configures hardened runtime signing (`codesign --force --options runtime
  --timestamp`), `notarytool submit --wait` and `spctl --assess --type execute`
  verification. Credentials are absent in this environment: no signed or
  notarized release exists.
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
- Current support statements must say published assets are unsigned/unnotarized
  and that no signed release exists yet, and clean external Mac Gatekeeper
  acceptance remains unverified. Do not describe the configured signing gate
  or local fake-tool dry-run as a completed signature/notarization/Gatekeeper
  receipt.

### Engineering recommendation before external/commercial distribution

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
# Repository should not contain or vendor a sing-box binary/source:
git ls-files | grep -iE 'sing-box|singbox'
# Only ProxyBot config/examples/docs paths are expected.

# Signing configuration is gated on CI secrets and must remain BLOCKED locally:
bash .github/scripts/macos-signing-preflight.sh --dry-run
# -> MACOS_SIGNING_STATUS: BLOCKED, missing CI secret names (values never printed)

# Real signing scripts are only invoked by the release workflow with secrets:
grep -rnE 'codesign|notarytool|stapler|spctl' .github/scripts .github/workflows minimal | head

# For a built archive (local example):
sh minimal/package.sh
tar -tzf minimal/dist/proxybot-min-*.tar.gz
# Expected entries: proxybot, LICENSE, THIRD_PARTY.md, THIRD_PARTY_INVENTORY.json,
# THIRD_PARTY_SBOM.cdx.json, THIRD_PARTY_LICENSES.md, uninstall.sh (no sing-box).

# Operator-side compatibility check (version not enforced by ProxyBot code):
sing-box version
proxybot gateway start --singbox /path/to/sing-box
```
