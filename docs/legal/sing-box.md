# Distribution, sing-box GPL-3.0 and macOS signing boundary

This document records engineering facts, current distribution shape and release
gates for ProxyBot. It is **an engineering boundary, not legal advice**. Before
bundling, modifying or commercially distributing ProxyBot with sing-box, have a
qualified open-source licensing professional review the obligations.

## Current distribution facts (verified in repository, 2026-12-25)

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
| macOS code signing | **not signed / not notarized** |
| Windows code signing | no Authenticode step in packaging/release workflow |

### Repository evidence

- `minimal/THIRD_PARTY.md:3-14` — ProxyBot is MIT; Gateway Beta does not bundle
  sing-box; operator installs it separately; tested v1.14.4 with `with_gvisor`.
- Packaging contains only ProxyBot's binary and notices:
  - `minimal/package.sh:8-18` (macOS): `proxybot`, `LICENSE`,
    `THIRD_PARTY.md`, `uninstall.sh` + SHA-256.
  - `minimal/package.ps1:7-23` (Windows): `proxybot.exe`, `LICENSE`,
    `THIRD_PARTY.md` + SHA-256.
  - `.github/workflows/minimal-release.yml:88-102` and `:113-132` build and
    upload those same archives; `:134-162` publishes them.
  - `.github/workflows/minimal-ci.yml:44-53` checks the macOS archive manifest
    and rejects any entry matching `sing-box`.
  - `minimal/install.sh:81-103` downloads/extracts only the ProxyBot archive and
    checksum; `:117-118` only prints a hint to install sing-box separately.
  - `git ls-files` shows no sing-box binary or vendored source in the repository
    (only ProxyBot config/examples/docs).
- Config generation and process invocation:
  - `minimal/src/singbox_config.rs:133-203` builds JSON headers/outbounds/rules;
    `:226-234` routes TCP/80 to the transparent adapter and TCP/443 to the `mitm`
    outbound; `:240-254` builds the TUN config.
  - `minimal/src/gateway_run.rs:191-216` discovers the operator-supplied binary;
    `:493-503` runs `sing-box check -c <config>`; `:505-520` spawns
    `sing-box run -c <config>`.
  - `minimal/src/launchd.rs:134-152` accepts an explicit/env/known-path sing-box
    binary for the service plist.
- No macOS signing/notarization implementation:
  - `minimal/package.sh:8-18` and `.github/workflows/minimal-release.yml:55-132`
    run `cargo build --release` and `tar`, then SHA-256; there is no `codesign`,
    `notarytool`, `stapler` or `spctl` step and no signing secrets/config in the
    repository.
  - The minimal CLI is distributed as a standalone tarball binary, not a signed
    `.app`/DMG bundle; no entitlements file is committed.
  - ADR-0006 recorded a signed/notarized contract for the former Tauri desktop;
    ADR-0012 moved the active product to the minimal CLI, and ADR-0014 records
    that the current minimal release outputs are unsigned/unnotarized.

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

- The active minimal release workflow (`minimal/package.sh:8-18`,
  `.github/workflows/minimal-release.yml:55-132`) builds a raw release binary,
  archives it with notices, and publishes SHA-256 checksums.
- There is no Developer ID signing, hardened-runtime configuration, notarization
  or stapling step, and no signing credentials/workflow secret references.
- Published macOS 2.0.0 assets were produced by this unsigned workflow; the
  prepared 2.1.0 candidate uses the same workflow. Treat them as
  checksum-verified but **unsigned and not notarized**.
- There is no `.app` or DMG bundle; the artifact is a CLI binary in a tarball.
  Windows packaging also has no Authenticode signing step.

### Gatekeeper experience (engineering caution, not a guarantee)

- Gatekeeper/quarantine behavior depends on how the archive reaches the Mac,
  whether `com.apple.quarantine` is applied (for example by browser downloads or
  certain GUI tools), and local MDM/security policy. `curl` installs from a
  terminal often do not apply the same quarantine attribute as a browser
  download, so developer experiences can differ from an external Mac.
- Unsigned/unnotarized binaries can be warned about or blocked by Gatekeeper or
  enterprise policy; this repository does not claim universal launch success or
  provide instructions to disable Gatekeeper.
- Current support statements must say signing/notarization is not provided, and
  clean external Mac Gatekeeper acceptance remains unverified.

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

# Packaging/release workflows should have no signing/notarization step:
grep -rnE 'codesign|notarytool|stapler|spctl' minimal .github/workflows || true

# For a built archive (local example):
sh minimal/package.sh
tar -tzf minimal/dist/proxybot-min-*.tar.gz
# Expected entries: proxybot, LICENSE, THIRD_PARTY.md, uninstall.sh (no sing-box).

# Operator-side compatibility check (version not enforced by ProxyBot code):
sing-box version
proxybot gateway start --singbox /path/to/sing-box
```
