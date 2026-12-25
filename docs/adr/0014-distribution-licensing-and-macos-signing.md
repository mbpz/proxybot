# ADR-0014: Distribution licensing boundary, sing-box GPL-3.0 and macOS signing

- **Status:** Accepted (engineering boundary; not a legal opinion)
- **Date:** 2026-12-25
- **Issue:** MIN-14
- **Scope:** current Beta distribution shape, future sing-box bundling or
  modification triggers, version-validation obligations, macOS signing and
  notarization, commercial/external distribution gates
- **Related:** ADR-0010 (Gateway Beta boundary), ADR-0012 (minimal release),
  ADR-0006 (former Tauri signed-release contract), ADR-0013 (ingress adapter)

## Context

ProxyBot itself is MIT-licensed. Gateway Beta uses sing-box, which is GPL-3.0,
as a separate user-supplied process. The active minimal CLI release workflow
builds a standalone `proxybot` binary and publishes checksummed archives; it
does not sign or notarize macOS binaries. The former desktop release contract
(ADR-0006) required signed/notarized artifacts, but ADR-0012 moved the active
release path to the minimal CLI without implementing those signing steps.

This ADR records the engineering boundary and release gates. It is **not legal
advice**, and it does not replace review by qualified open-source licensing
counsel before bundling, modification or commercial/external distribution.

## Confirmed facts (repository, 2026-12-25)

1. **sing-box is not bundled or modified.**
   - `minimal/THIRD_PARTY.md:3-14` states ProxyBot does not bundle sing-box;
     the operator installs it separately.
   - Packaging copies only the ProxyBot binary and notice files:
     `minimal/package.sh:8-18` (macOS tarball), `minimal/package.ps1:7-23`
     (Windows ZIP), and `.github/workflows/minimal-release.yml:88-102`,
     `:113-132`.
   - The macOS CI archive check rejects any entry matching `sing-box`:
     `.github/workflows/minimal-ci.yml:44-53`.
   - `minimal/install.sh:81-103` downloads only the ProxyBot archive/checksum;
     it does not install sing-box (`:117-118` only prints a gateway hint).
   - `git ls-files` finds no sing-box binary or vendored sing-box source; only
     ProxyBot config/examples and docs reference it.
2. **Integration is process-level config generation, not linking.**
   `minimal/src/singbox_config.rs:133-203` generates JSON outbounds/rules;
   `minimal/src/gateway_run.rs:191-216` discovers a user binary via
   `--singbox`, `PROXYBOT_SINGBOX_BIN`, known paths or `PATH`;
   `gateway_run.rs:493-510` runs `sing-box check -c <config>` and then
   `sing-box run -c <config>` as a child process. `minimal/src/launchd.rs:134-152`
   checks the operator-supplied path for service installation.
3. **No exact sing-box version enforcement in code.**
   The documentation records the validated baseline (v1.14.4, revision
   `c005f35300ce76427dc285481ec5695f5b179cd2`, Go 1.26.10, `with_gvisor` /
   `with_quic`, unmodified), and the config check catches some incompatibilities.
   `find_singbox` and `launchd.rs` only check path existence; neither runs
   `sing-box version` nor validates revision/build tags.
4. **macOS assets are unsigned and not notarized.**
   `minimal/package.sh:8-18` copies the raw `cargo build --release` binary into
   a tarball and creates a SHA-256 file. `.github/workflows/minimal-release.yml:55-132`
   builds/tars the binary and uploads artifacts; `:134-162` publishes them. No
   step invokes `codesign`, `notarytool`, `stapler` or `spctl`, and no
   `.app`/DMG/entitlements or signing secrets are present in the repository.
   The same is true of the Windows packaging path (no Authenticode signing
   step). Current evidence therefore treats published macOS 2.0.0 artifacts as
   checksum-verified but unsigned/unnotarized.

## Decision

1. **Keep the current Beta distribution shape:** sing-box remains a
   user-supplied, unmodified, separate GPL-3.0 process. ProxyBot does not bundle,
   redistribute or modify sing-box, and must not describe sing-box as
   MIT-licensed or otherwise covered by ProxyBot's MIT license.
2. **Record and verify the distribution boundary in CI/release:** release
   archives continue to contain only ProxyBot's binary and `LICENSE` /
   `THIRD_PARTY.md` (plus `uninstall.sh` on macOS), and the existing manifest
   check must keep rejecting bundled sing-box entries. Any change to this shape
   requires a new/updated ADR and qualified legal review before release.
3. **Be explicit about signing status:** current macOS artifacts are
   checksum-verified only, not Developer ID signed and not notarized. Support
   documentation must not claim signed/notarized status or frictionless
   Gatekeeper acceptance on clean external Macs.
4. **Gate future bundling/modification/commercial distribution:** before
   bundling or instrumenting sing-box (for example for a future ingress adapter),
   modifying/forking it, linking/embedding it, or distributing ProxyBot
   commercially/externally, complete the legal/engineering review and release
   gates in `docs/legal/sing-box.md` and `docs/release-checklist.md`:
   - determine GPL-3.0 obligations with qualified counsel, including license
     text, copyright notices, corresponding source or valid written offer,
     build scripts/patches, installation information if applicable, and no
     additional restrictions;
   - record exact version/revision/build tags/checksums and enforce compatible
     version/build validation before launch/release;
   - implement Developer ID signing, hardened runtime, notarization and
     verification/stapling as applicable, and verify Gatekeeper behavior on a
     clean external macOS machine;
   - do not present this engineering checklist as legal advice or as a
     completed legal clearance.
5. **Commercial distribution does not relax GPL obligations for GPL-covered
   code.** Charging for ProxyBot or support does not remove obligations attached
   to distributed GPL-covered components; the exact obligations and interaction
   model require qualified counsel before commercial release.

## Consequences

- The Beta can continue to ship checksummed MIT ProxyBot archives without
  bundling sing-box; the operator remains responsible for obtaining sing-box
  and its GPL compliance.
- Current external macOS support is limited by unsigned/unnotarized status;
  Gatekeeper may warn or block depending on download path, quarantine attributes
  and host policy. Clean external Mac and Gatekeeper acceptance remain pending.
- Future ingress/sing-box integration work (ADR-0013) or bundling/modification
  becomes a licensing + signing release gate, not just a code change.
- Version compatibility remains documentation/config-check based in the current
  Beta, not an enforced exact version check.

## Evidence

- `docs/legal/sing-box.md`
- `minimal/THIRD_PARTY.md:3-14`
- `minimal/package.sh:8-18`, `minimal/package.ps1:7-23`
- `.github/workflows/minimal-ci.yml:44-53`
- `.github/workflows/minimal-release.yml:55-162`
- `minimal/install.sh:81-118`
- `minimal/src/singbox_config.rs:133-203`, `minimal/src/gateway_run.rs:191-216`,
  `:493-510`, `minimal/src/launchd.rs:134-152`
- `docs/adr/0006-single-product-version-and-release-contract.md`,
  `docs/adr/0010-gateway-beta-boundary.md`,
  `docs/adr/0012-minimal-multiplatform-release.md`

## Pending / requires decision by owner or counsel

- Qualified review of GPL-3.0 obligations before bundling/modification/
  commercial or external distribution has not been performed.
- Whether to invest in an Apple Developer ID identity, notarization credentials,
  hardened-runtime entitlements and a signing/notarization CI pipeline is a
  product/owner decision; none is implemented.
- Explicit sing-box version/build validation is not implemented; only
  path existence and `sing-box check` are enforced.
- Clean external macOS Gatekeeper acceptance for signed and unsigned artifacts
  has not been verified.
