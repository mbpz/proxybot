# Desktop release channel, artifact and signing contract (MIN-38 / PB2-D6)

- **Status:** **SKELETON / NOT A RELEASE.** D6-A/B/C engineering skeleton only;
  no Desktop tag, GitHub Release, real signing, notarization, Gatekeeper,
  clean-external-Mac, Windows runtime or physical-device acceptance is claimed.
- **Date:** 2026-12-27
- **Baseline / worktree:** `main@02c2875a24a000de7d73465bea57f13af7d1c04a`,
  branch `dsh/pb2-d6-desktop-release` at
  `.agents/worktrees/dsh-pb2-d6-desktop-release`.
- **Scope:** new Desktop-only workflows, scripts, tests, this contract and the
  MIN-38 report/evidence. Existing `desktop/` files, `minimal/` release flow and
  MIN-23 scripts are unchanged and read-only inputs.
- **Product state:** D3-D5 productization is incomplete. The locked spike
  package is `proxybot-desktop-spike` version `0.0.1`; it is not a ProxyBot 2.0
  release. MIN-26 GA/default switch is not part of this work.

## 1. Channels, tags and ProxyBot 2.0 generational mapping (D6-A)

### 1.1 Independent immutable tag channels

| Channel | Tag form | Owner / rule |
| --- | --- | --- |
| Lite (existing) | `minimal-vX.Y.Z` | Existing `minimal-release.yml` contract. `minimal-v2.1.1` and its assets are historical, immutable and **not** rewritten or moved by this work. |
| Desktop Preview (new) | `desktop-vX.Y.Z-preview.N` | `desktop-preview-release.yml`, where `N` is a positive integer with no leading zero. Explicit unsigned Preview only. |
| Desktop stable (gate only) | `desktop-vX.Y.Z` | `desktop-stable-release.yml`; fails closed until real signing/notarization/stapler/Gatekeeper evidence exists. It does not publish in this skeleton. |

`desktop-v*` is a separate namespace; Desktop must never reuse a `minimal-v*`
tag. The validator `validate-desktop-release-tag.sh` explicitly rejects
`minimal-*` with a Lite/Desktop channel error. Any published tag is immutable:
never delete, move, force-push or reuse it for a different commit or generation.

### 1.2 Tag validation (fail closed)

`validate-desktop-release-tag.sh <tag> [manifest] [expected-head]` requires all
of the following:

1. The tag matches exactly `desktop-vX.Y.Z` or
   `desktop-vX.Y.Z-preview.N`; `preview.0`, missing numbers, `rc`, leading-zero
   numeric components and all other formats are rejected.
2. The tag ref exists and is an **annotated** tag (`git cat-file -t` is `tag`);
   lightweight tags are rejected.
3. The peeled tag commit is a full 40-character SHA and equals the checked-out
   expected commit when `expected-head` is supplied.
4. The tag version equals `package.version` in `desktop/Cargo.toml`.
5. The tag version also equals the matching `proxybot-desktop-spike` package
   version in `desktop/Cargo.lock` (not just the manifest).

It prints `tag=`, `version=`, `channel=preview|stable`, `preview_number=`,
`commit=` and `package_name=` lines for `$GITHUB_OUTPUT`. The Preview workflow
re-checks the channel and the publish job re-verifies that the tag still points
at the validated commit before attaching assets.

### 1.3 Deployment / release-time mapping

**ProxyBot 2.0 is a planning product-generation name, not a tag.** Before any
release, the issue and Release note must record the concrete immutable mapping
`generation name -> tag -> peeled commit`. A tag/commit mismatch is a stop
condition; do not substitute the generation name for a tag or version.

| Planning generation | Intended tag universe | Commit mapping | Current status |
| --- | --- | --- | --- |
| ProxyBot 2.0 Preview generation | `desktop-v2.0.0-preview.N` | The annotated tag's peeled commit, recorded in the release issue/note before publication | **Not created.** The current locked Desktop package is `0.0.1`; no 2.0 tag or commit mapping exists yet. |
| ProxyBot 2.0 stable generation | `desktop-v2.0.0` | Same rule; stable tag is allowed only after all signing, clean-machine, Windows-boundary and physical gates | **Not created / fail-closed.** No GA claim. |
| Current Desktop D0-D5 skeleton | No release tag; fake-tool local fixtures only (`desktop-v0.0.1-preview.1` in tests is synthetic) | Synthetic `012345...` commit only in tests | Skeleton only; no published artifact. |
| Historical Lite 2.1.1 | `minimal-v2.1.1` | Existing historical Lite tag/commit, untouched | **Unchanged.** It is not mapped to the Desktop channel. |

At release time the mapping must name the exact tag and commit; until then the
only truthful status is "not created". This document does not authorize creating
`desktop-v2.0.0*` tags or moving `minimal-v2.1.1`.

## 2. Pinned Rune source, lockfile and license inputs (D6-B)

The read-only inputs at the baseline are:

- `desktop/rune-pin.json`: Rune git `https://github.com/anomalyco/rune` at
  `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`, 39 active crates, 11 selected
  features, 7594 verified git blobs and six recorded license/notice files.
- `desktop/Cargo.toml` / `desktop/Cargo.git.toml`: both pin that URL/rev and the
  selected features; no path/patch override.
- `desktop/Cargo.lock`: 74 packages, 50 Rune git packages (49 `rune*` plus
  `procwatch`), 23 registry packages and one workspace package; no `sing-box`,
  no `psychoscript`, no local path package. SHA-256:
  `65344b6c2c4d982830571088303ea8c02197fcf5529db9fcaba45911fc7b4466`.
- Six license/notice texts under `desktop/licenses/` (Rune, Rune third-party,
  Inter, IBM Plex Mono, Rune a11y, Rune SVG) plus
  `desktop/THIRD_PARTY_NOTICES.md` and the repository root `LICENSE`.
- `minimal/Cargo.toml` remains free of Rune.

The new `desktop_release_inventory.py` reuses the MIN-47 inputs without
modifying them. It verifies the pin/lock hashes, git-source lock shape, Rune
URL/rev/features, registry checksums, the absence of path entries, `sing-box` and
`psychoscript`, the no-Rune guard for `minimal/`, and the six license hashes. It
emits deterministic:

- `THIRD_PARTY_INVENTORY.json` (schema 1): 74 locked packages, 50 Rune git,
  23 registry, 1 workspace, 6 recorded license files, 22 **UNKNOWN**
  transitive crates.io license entries; each record includes source/version and
  recorded hashes, not a legal clearance.
- `THIRD_PARTY_SBOM.cdx.json`: CycloneDX 1.5 with 73 components (the workspace
  root is excluded); Rune/tokio are recorded as MIT, other registry packages
  carry an explicit UNKNOWN license marker; no `sing-box`.

The Preview workflow calls the existing
`desktop/scripts/check_rune_pin.py --no-source` (manifest, git-source lock,
features, six license hashes) and runs the inventory/SBOM generator. **The full
MIN-47 clean git-source fetch/build gate remains a separate prerequisite**:
`desktop/scripts/git-source-gate.sh` requires a clean isolated Cargo home and
network/proxy fetch and is not re-run by this D6 task or by the lightweight
workflow step. The existing MIN-47 record
(`docs/status/2026-12-27-min47-rune-git-source-windows-gate.md`) records its
clean git-source PASS; this skeleton does not replace, weaken or silently skip
that evidence. A future real Preview build must have the full gate recorded,
including the pinned rev, lock and rune-preview build-script fingerprint.

## 3. Preview workflow and artifact contract

### 3.1 Workflow

`.github/workflows/desktop-preview-release.yml` is triggered only by
`desktop-v*-preview.*` tag pushes. Jobs:

1. `validate`: checkout full history, run the tag/version/commit validator and
   require `channel=preview`.
2. `supply-chain`: checkout the validated commit, run the MIN-47 pin checker and
   deterministic inventory/SBOM generation, upload `desktop-supply-chain`.
3. `build-macos` (`macos-latest`): verify checkout equals the validated commit,
   install stable Rust, run the pin check, build
   `desktop/Cargo.toml` with `--release --locked`, regenerate the inventory,
   assert the unsigned Preview status, package/verify the bundle and upload
   `desktop-preview-macos-arm64`.
4. `windows-compile-boundary` (`windows-latest`): verify checkout equals the
   validated commit and run `cargo check --locked`; upload only
   `windows-status.txt` containing `COMPILE_ONLY_NO_PREVIEW_ARTIFACT`.
5. `publish-preview`: verify checkout/tag commit, download the Preview and
   Windows-status artifacts, re-run the Preview verifier, re-check the tag, and
   create a prerelease whose title/body explicitly say **UNSIGNED, NOT
   NOTARIZED**. No Apple secret is referenced anywhere in this workflow.

The current build command targets the spike binary
`desktop/target/release/proxybot-desktop-spike`, while the packaged .app uses
the canonical Desktop identity `ProxyBot.app` / `ProxyBot` below. When D3-D5
renames the package/binary, the workflow binary path and this contract must be
updated together; the skeleton does not hide that transition.

### 3.2 Package identity and contents

`desktop_release_package.py` packages an already-built binary and refuses to
create a stable package without evidence. Canonical Preview identity:

- App: `ProxyBot.app`
- Bundle id: `com.proxybot.desktop` (not the spike's
  `com.proxybot.rune-spike`)
- Executable: `Contents/MacOS/ProxyBot`
- `CFBundleName`: `ProxyBot`; `CFBundleDisplayName`: `ProxyBot Preview`
  (Preview) or `ProxyBot` (stable)
- `CFBundleShortVersionString` and `CFBundleVersion`: the tag/Cargo version
- `LSMinimumSystemVersion`: `13.0`, `CFBundlePackageType=APPL`

The app contains `Contents/Info.plist`, the executable, the root `LICENSE`, the
Desktop `THIRD_PARTY_NOTICES.md`, the six license files, the deterministic
inventory/SBOM and `RELEASE-STATUS.txt` under `Contents/Resources/`. The same
license, notice, inventory, SBOM and status files are also at the archive top
level for auditability.

The deterministic archive is named
`proxybot-desktop-<version>-<channel>-macos-arm64.tar.gz` (for the current
synthetic test, `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`); the
Preview number appears in the tag/manifest, not in the archive filename.
Archives use sorted paths, `mtime=0`, uid/gid 0 and empty user/group names, with
a gzip mtime of 0. The sidecar `<archive>.sha256`, `release-manifest.json`
(schemaVersion 1) and `RELEASE-STATUS.txt` accompany it. The manifest records:

- release channel, preview flag, tag, version, preview number and commit;
- source repository, desktop directory, tag/version/commit;
- bundle id/executable/version/display name;
- signing status and booleans (Preview:
  `unsigned-preview-not-notarized`, `unsigned=true`, `notarized/stapled/gatekeeper=false`);
- macOS arm64 artifact and the separate Windows compile-boundary status
  (`artifact=null`, `signing=unsigned-not-configured`);
- license/notice hashes, inventory/SBOM hashes and six license-file hashes,
  including the 22 UNKNOWN transitive license count;
- archive name/bytes/SHA-256 and every packaged file's path/bytes/SHA-256.

Packaging refuses output under `minimal/`, `desktop/artifacts/` or `crates/`
and refuses a non-empty output directory. Verification rejects forbidden
`proxybot-min`, `minimal/`, installer, CA key, capture/history, peer, rules and
profile entries. No historical artifact or Lite binary/CA/rules/profile is
copied into the package.

### 3.3 Windows x64 boundary

Windows x64 is **compile-only** in this skeleton. The Preview workflow runs
`cargo check --locked` on `windows-latest` and records
`COMPILE_ONLY_NO_PREVIEW_ARTIFACT`; it produces no Windows Preview binary/app,
no Windows installer and no Windows Release asset. The manifest's Windows entry
is explicitly `compile-boundary-only-not-a-preview-artifact` with
`signing=unsigned-not-configured`. Rune's actual Windows `bundle` capability is
**UNKNOWN** and has not been proven; a compile result is not runtime or window
acceptance. MIN-47's Windows precheck was also compile-only.

## 4. Signing, notarization and fail-closed stable gate (D6-C)

### 4.1 Preview

Unsigned Preview artifacts must be explicitly labelled `unsigned`, `preview` and
`not-notarized` in the archive status file, manifest and GitHub prerelease
title/body. `desktop-signing-preflight.sh --preview` prints
`DESKTOP_SIGNING_STATUS: PREVIEW_UNSIGNED_NOT_NOTARIZED` and reads no secrets.
The Preview workflow contains no `secrets.` reference. It does not run
`codesign`, `notarytool`, `stapler` or `spctl` and does not fabricate receipts.

### 4.2 Stable requirements

Stable macOS artifacts require all of the following, with real receipts from a
later dedicated signing pipeline:

1. Developer ID Application signing.
2. Hardened runtime.
3. `codesign --verify` success.
4. Apple notarization status `Accepted`.
5. Stapled ticket validation.
6. Gatekeeper acceptance on a clean external Mac (separate machine evidence).

The stable workflow (`desktop-stable-release.yml`) is deliberately only a
fail-closed gate in this skeleton: it validates the stable tag, checks the
presence of the six required CI secret **names** and macOS tools at step level,
then requires a verified evidence file. It has no build, signing, notarization,
upload or Release-publish action and no `contents: write`. The seven secret
names are mapped only on the preflight step:

- `DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64`
- `DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD`
- `DESKTOP_MACOS_KEYCHAIN_PASSWORD`
- `DESKTOP_APPLE_NOTARY_KEY_ID`
- `DESKTOP_APPLE_NOTARY_ISSUER_ID`
- `DESKTOP_APPLE_NOTARY_KEY_P8_BASE64`
- optional `DESKTOP_MACOS_SIGNING_IDENTITY` (not required by the preflight)

The preflight checks environment-variable presence and tool names only; it
never prints secret values, reads unrelated local secrets or contacts Apple.
The stable evidence JSON (schemaVersion 1) must declare:

```json
{
  "schemaVersion": 1,
  "channel": "stable",
  "bundleId": "com.proxybot.desktop",
  "version": "2.0.0",
  "developerId": true,
  "hardenedRuntime": true,
  "codesignVerified": true,
  "notarizationStatus": "Accepted",
  "staplerValidated": true,
  "gatekeeperAccepted": true
}
```

`desktop_release_package.py stable-gate` checks only that the JSON fields and
tag/version/commit shape match this schema; it does **not** cryptographically
verify Apple receipts and performs no signing. It is a fail-closed placeholder,
not evidence that the requirements were met. Do not set
`DESKTOP_STABLE_SIGNING_EVIDENCE` or a signing secret unless real, externally
verifiable receipts exist. Real credentials, notarization, stapling,
Gatekeeper and clean-external-Mac evidence are **BLOCKED/UNKNOWN** in the
current environment; no such receipt has been created here.

## 5. Fake-tool regression (D6-D)

Run from the repository root:

```sh
bash .github/scripts/test-desktop-release-contract.sh
```

The test uses temporary git repositories, synthetic tags/commits, a fake shell
binary and fake signing tools/environment only. It does not fetch Rune, sign,
notarize, call Gatekeeper, read real secrets, tag this repo or publish anything.
`PASS=17` currently covers:

1. Bash/Python syntax for the new scripts.
2. Annotated Preview/stable tags with matching version/commit accepted;
   tag/branch commit mismatch, tag/manifest/lock version mismatch, malformed
   forms, lightweight tags and `minimal-v*` channel reuse rejected.
3. MIN-47 pin check (`--no-source`), deterministic inventory/SBOM and
   license/package assertions (74/50/23/6/22; 73 SBOM components; no sing-box).
4. Preview bundle/archive/checksums/source manifest/license/SBOM inclusion;
   identical inputs produce byte-identical archive, sidecar and manifest.
5. Packaging refuses output under `minimal/`; Preview cannot pass stable gates;
   missing signing evidence fails closed.
6. Tampered manifest source commit rejected; mutations rejected after
   rehashing: archive checksum tamper, missing license/SBOM, forbidden Lite
   asset, wrong bundle id, wrong bundle version.
7. Signing preflight: Preview unsigned, stable BLOCKED with missing secret
   names/tools, READY with names+fake tools, never prints secret values.
8. PyYAML workflow assertions: Preview tag trigger/no `secrets.`/explicit
   unsigned prerelease; stable no publish/`contents: write`, secrets only on the
   preflight step-level env; contract workflow has no secrets.

## 6. Blockers and non-claims

- **BLOCKED / NOT IMPLEMENTED:** D3-D5 productization, real `rune bundle`
  capability and a real Preview binary; clean-machine install/launch/upgrade/
  uninstall; a real macOS Preview build; full external Mac validation.
- **BLOCKED:** Apple Developer ID credentials, real codesign/notarization/
  stapler/Gatekeeper receipts and clean external Mac evidence. The stable
  workflow is fail-closed and the current skeleton publishes nothing.
- **UNKNOWN:** Rune Windows x64 bundle capability; no Windows Preview artifact
  or Windows real runtime evidence exists. Windows signing is separately
  recorded as `unsigned-not-configured`.
- **UNRESOLVED:** 22 transitive registry license entries are explicitly
  `UNKNOWN`; six recorded Rune/Inter/Plex notices are verified hashes only, not
  legal clearance.
- **BLOCKED:** physical iPhone/Android/desktop WireGuard Gateway acceptance per
  MIN-24 remains separate; this Desktop Preview skeleton is not a substitute
  and no physical device was tested.
- **NOT DONE:** MIN-38 issue Done, any tag/Release/GA, MIN-26 default switch,
  MIN-23/MIN-24 blocked gates. No main, push, Linear, tag or Release change was
  made by this work.

This D6-A/B/C skeleton and D6-D fake-tool evidence stop for supervisor review.
