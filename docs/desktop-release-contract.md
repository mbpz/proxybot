# Desktop release channel, artifact and signing contract (MIN-38 / PB2-D6)

- **Status:** **OPEN-SOURCE COMMUNITY PREVIEW PUBLISHED; NOT STABLE/GA.**
  The unsigned macOS arm64 community Preview is published and upgrade-tested;
  this does not claim stable distribution, Apple Developer ID signing,
  notarization, Gatekeeper acceptance, Windows runtime or physical-device
  acceptance. The paragraphs and later sections that describe the original
  D6 engineering skeleton remain historical records of how this contract was
  built.
- **Date:** 2026-12-31 (latest 0.0.2 Preview update)
- **Baseline / worktree:** originally `main@02c2875a24a000de7d73465bea57f13af7d1c04a`;
  synced in this branch with `main@b498080ba06faa88ce727d4b744e80189de0e6cf`
  (MIN-34/D3 merge) for the final lock, then accepted into `main` by fast-forward
  at `80d685c`. Implementation branch: `dsh/pb2-d6-desktop-release` at
  `.agents/worktrees/dsh-pb2-d6-desktop-release`.
- **Scope:** new Desktop-only workflows, scripts, tests, this contract and the
  MIN-38 report/evidence. MIN-38 does not edit existing `desktop/` files; this
  branch merged `main@b498080` so the accepted MIN-34/D3 `desktop/` changes are
  upstream inputs. `minimal/` release flow and MIN-23 scripts are unchanged and
  read-only inputs.
- **Original baseline product state:** D3/MIN-34 was accepted and merged on
  `main@b498080`; at that baseline the locked package was
  `proxybot-desktop-spike` version `0.0.1`, not a ProxyBot 2.0 release. The
  MIN-79 section below records the later published `0.0.2` Preview.
  MIN-26 GA/default switch is not part of this work.

## 0. MIN-79 published 0.0.2 upgrade

On 2026-12-31 the owner approved and the project published the annotated tag
`desktop-v0.0.2-preview.1` at commit `3cb4e40`. GitHub Actions run
`52921276279` built and published the unsigned arm64 community Preview only
after validating the tag/version/commit, policy, licenses, unsigned state and
manifest. The immutable `desktop-v0.0.1-preview.5` artifact at version `0.0.1`
remains the upgrade baseline.

The version change is bound through `desktop/Cargo.toml`,
`desktop/Cargo.git.toml`, the root package in `desktop/Cargo.lock`, the Rune pin
lock hash, and the hash-pinned open-source community Preview policy. These
values changed together. The published `0.0.2` artifact was verified and used
for a real isolated Preview.5 → `0.0.2` upgrade returning `action=upgraded`;
its profile CA/history/sentinel bytes were unchanged. Installer rollback
injection remains an independent gate; passing it does not promote the
community Preview to stable, signed or notarized distribution.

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
| ProxyBot 2.0 Preview generation | `desktop-v2.0.0-preview.N` | The annotated tag's peeled commit, recorded in the release issue/note before publication | **Not created.** The current locked Desktop package is `0.0.2`; no 2.0 tag or commit mapping exists yet. |
| ProxyBot 2.0 stable generation | `desktop-v2.0.0` | Same rule; stable tag is allowed only after all signing, clean-machine, Windows-boundary and physical gates | **Not created / fail-closed.** No GA claim. |
| Original Desktop D0-D5 skeleton | No release tag; fake-tool local fixtures only (`desktop-v0.0.1-preview.1` in tests is synthetic) | Synthetic `012345...` commit only in tests | Historical skeleton; no published artifact. |
| Published MIN-79 upgrade | `desktop-v0.0.2-preview.1` | Annotated tag peels to `3cb4e40ea1217b6b7f0e42964a4c9e62abe9788a` | Official CI-only unsigned arm64 community Preview; verified upgrade target from immutable Preview.5 (`0.0.1`). |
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
  selected features; Rune remains fixed git-only, with no Rune path/patch
  override. D3 adds only the allowed first-party local path dependencies
  `proxybot-core` and `proxybot-engine`, whose crate manifests declare MIT;
  inventory verifies the local path set and does not treat Rune as local.
- `desktop/Cargo.lock` (D3 final): 307 packages, 50 Rune git packages (49
  `rune*` plus `procwatch`), 254 registry packages and three local packages
  (`proxybot-desktop-spike`, `proxybot-core`, `proxybot-engine`); no
  `sing-box`, no `psychoscript`, no Rune path source. SHA-256:
  `d564d837f67269c3441fa715d3c9be9b9555a9ff4951a5151ae86ac1541b3ead`.
- Six license/notice texts under `desktop/licenses/` (Rune, Rune third-party,
  Inter, IBM Plex Mono, Rune a11y, Rune SVG) plus
  `desktop/THIRD_PARTY_NOTICES.md` and the repository root `LICENSE`.
- `minimal/Cargo.toml` remains free of Rune.

The new `desktop_release_inventory.py` reuses the MIN-47 inputs without
modifying them. It verifies the pin/lock hashes, git-source lock shape, Rune
URL/rev/features, registry checksums, the absence of Rune path/patch entries,
the allowed local first-party path set, `sing-box` and `psychoscript`, the
no-Rune guard for `minimal/`, and the required recorded
Rune/Inter/Plex license hashes (required-file set, not a fixed count). It emits
deterministic:

- `THIRD_PARTY_INVENTORY.json` (schema 2, D6-E). Package, registry, workspace,
  Rune-git, direct/release-graph, text, bundle, component, notice and UNKNOWN
  counts are **derived from `desktop/Cargo.lock`, `cargo metadata` and the
  local fetched inputs**, not fixed constants. With the D3 final lock the
  current D6-F result is 307 locked packages, 50 Rune git, 254 registry, 3
  workspace/local packages, 6 recorded pinned license files, 306 SBOM
  components, **306 traceable packages**, and **1 UNKNOWN license/notice
  package** (`rune-a11y`). D6-F verified the seven previously text-less
  registry packages from exact upstream provenance; the earlier D6-E snapshot
  was 299 traceable / 8 UNKNOWN. After any future lock/pin change,
  regenerate and re-evidence; do not edit snapshot numbers into the script.
- `THIRD_PARTY_LICENSES.md`: deterministic full unique normalized
  license/notice text bundle (LF-normalized, sorted, SHA-256 hashed) collected
  from local fetched registry `.crate` archives and the pinned Rune checkout.
- `THIRD_PARTY_NOTICES.md`: generated deterministic notice/attribution index,
  preserved Rune obligations, remaining UNKNOWN list and bundle text index.
- `licenses/`: byte-verified pinned Rune/Inter/Plex/A11y/SVG copies plus
  deduplicated normalized `licenses/texts/<sha256>.txt` files referenced by
  every `licenseFiles` entry in the inventory.
- `THIRD_PARTY_SBOM.cdx.json`: CycloneDX 1.5 with components derived from the
  same lock/package set (root excluded), declared/normalized SPDX or explicit
  UNKNOWN license states and notice/text SHA-256 properties; no `sing-box`.

License modeling is per package/notice, not blanket Rune MIT:

- 47 explicit audited Rune MIT packages carry the Rune workspace MIT license
  plus the Rune root third-party notice (`RUNE_KNOWN_MIT_NAMES` in the script);
  a Rune package outside that explicit list becomes `UNKNOWN`.
- `rune-svg` is **`MIT AND BSD-3-Clause`**, with the pinned
  `RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt`, Rune LICENSE and root notice required.
- `rune-text-fonts` is **`MIT AND OFL-1.1`**, with pinned Inter and IBM Plex Mono
  OFL texts, Rune LICENSE and root notice required.
- `rune-a11y` is **`UNKNOWN`** (not cleared SPDX composition) and carries its
  `RUNE-A11Y-THIRD_PARTY_NOTICES.md` obligations: AccessKit (Apache-2.0 OR
  MIT), Chromium BSD-style and kurbo (Apache-2.0 OR MIT).
- Registry packages are `traceable` only when their Cargo metadata license
  expression is valid SPDX (legacy Cargo `A/B` slash forms are normalized to
  `A OR B` and the raw expression is retained) **and** at least one actual
  LICENSE/COPYING/NOTICE/UNLICENSE/OFL text was collected from the local
  fetched `.crate` archive (or extracted source fallback) and hashed. Malformed
  SPDX, missing text, or unrecognized packages stay `UNKNOWN` with explicit
  reasons; 7 registry crates (`alloc-stdlib` 0.2.4/0.3.0, `asn1-rs-impl`,
  `boringtun`, `r-efi`, `rsqlite-vfs`, `valuable`) ship no license/notice text
  and remain UNKNOWN; `tokio` is MIT and traceable from collected crate texts.
- First-party root/local workspace packages (`proxybot-desktop-spike` MIT from
  root `LICENSE`; `proxybot-core`/`proxybot-engine` MIT from their manifests)
  are traceable with root LICENSE/notice bundle obligations; any local crate
  not explicitly MIT becomes `UNKNOWN`.
- `rune-a11y` remains `UNKNOWN` (its NOTICE file is bundled and preserved); no
  declared SPDX value is ever reported as cleared without collected text.

Strict `--require-clear` (without a community policy) passes only when every
package is traceable (valid SPDX or explicit workspace MIT, collected/hashed
license text, verified notices, zero UNKNOWN). D6-L adds an explicit
open-source-community Preview mode: `--require-clear
--community-release-policy .github/scripts/desktop_community_release_policy.json`
may pass only with the pinned owner-approved notice-preserved policy, exactly
one allowed `rune-a11y` UNKNOWN, and all required texts/notices/SBOM verified.
Strict/commercial invocation with no community policy stays fail-closed; stable
is separately fail-closed per §4 and D6-K.

The Preview workflow calls the existing
`desktop/scripts/check_rune_pin.py --no-source` (manifest, git-source lock,
features, required license hashes), runs `cargo fetch --locked` to populate the
registry cache and pinned Rune checkout, and runs
`desktop_release_inventory.py --require-clear` (strict) or, for the
open-source-community Preview, `--require-clear --community-release-policy
.github/scripts/desktop_community_release_policy.json` before
build/package/publish; an unknown not covered by the verified owner policy
fails closed (no release artifact). The Preview workflow also runs
`desktop_community_release_policy.py verify-artifact` on the packaged archive
before publication. **The full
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
2. `supply-chain`: checkout the validated commit, run the MIN-47 pin checker,
   `cargo fetch --locked`, then deterministic inventory/SBOM/license-notice
   bundle generation **with `--require-clear`** (fail closed on any UNKNOWN),
   and upload `desktop-supply-chain` including notices, `THIRD_PARTY_LICENSES.md`
   and the recursive `licenses/` bundle.
3. `build-macos` (`macos-latest`): verify checkout equals the validated commit,
   install stable Rust and `rustup target add aarch64-apple-darwin`, run the pin
   check, build the desktop with `cargo build --release --locked --target
   aarch64-apple-darwin --manifest-path desktop/Cargo.toml`, build the bundled
   arm64 minimal CLI with `cargo build --release --locked --target
   aarch64-apple-darwin --manifest-path minimal/Cargo.toml --target-dir
   desktop/target`, regenerate the inventory/license-notice bundle with
   `--require-clear`, assert the unsigned
   Preview status, package/verify the bundle (passing
   `--gateway-host-program desktop/target/aarch64-apple-darwin/release/proxybot`)
   and upload
   `desktop-preview-macos-arm64` including `THIRD_PARTY_LICENSES.md` and the
   recursive `licenses/` directory. The workflow uses the fixed arm64 binary
   path, not the host-default path.
   The single secret-free cargo fetch step after target/cache setup prefetches
   both `desktop/Cargo.toml` and `minimal/Cargo.toml` locked inputs; the cache
   key covers both `desktop/Cargo.lock` and `minimal/Cargo.lock`.
4. `windows-compile-boundary` (`windows-latest`): verify checkout equals the
   validated commit and run `cargo check --locked`; upload only
   `windows-status.txt` containing `COMPILE_ONLY_NO_PREVIEW_ARTIFACT`.
5. `publish-preview`: verify checkout/tag commit, download the Preview and
   Windows-status artifacts, re-run the Preview verifier, re-check the tag, and
   create a prerelease whose title/body explicitly say **UNSIGNED, NOT
   NOTARIZED**. No Apple secret is referenced anywhere in this workflow.

The current build command targets the arm64 spike binary
`desktop/target/aarch64-apple-darwin/release/proxybot-desktop-spike`, while the
packaged .app uses the canonical Desktop identity `ProxyBot.app` / `ProxyBot`
below. When D4-D5 renames the package/binary, the workflow binary path and this
contract must be updated together; the skeleton does not hide that transition.
The packager rejects anything except a regular executable thin 64-bit
little-endian Mach-O ARM64 `MH_EXECUTE`; shell scripts, x86_64 Mach-O and
malformed/fat files are rejected by `package` and `verify`. The test fixture is
a minimal synthetic Mach-O header, not a production binary.

### 3.2 Package identity and contents

`desktop_release_package.py` packages an already-built arm64 Mach-O binary and
only creates an unsigned Preview artifact. Stable packaging and verification are
unconditionally blocked (no evidence JSON is accepted). Canonical Preview
identity:

- App: `ProxyBot.app`
- Bundle id: `com.proxybot.desktop` (not the spike's
  `com.proxybot.rune-spike`)
- Executable: `Contents/MacOS/ProxyBot`
- `CFBundleName`: `ProxyBot`; `CFBundleDisplayName`: `ProxyBot Preview`
- `CFBundleShortVersionString` and `CFBundleVersion`: the tag/Cargo version
- `LSMinimumSystemVersion`: `13.0`, `CFBundlePackageType=APPL`

The app contains `Contents/Info.plist`, the executable, the root `LICENSE`, the
generated `THIRD_PARTY_NOTICES.md` and `THIRD_PARTY_LICENSES.md`, the pinned and
normalized license bundle under `licenses/`, the deterministic inventory/SBOM
and `RELEASE-STATUS.txt` under `Contents/Resources/`, plus the bundled arm64
minimal CLI sidecar at `Contents/Resources/bin/proxybot`. The same license, notice,
license-text bundle, inventory, SBOM and status files are also at the archive
top level for auditability; the packager/verifier check inventory bundle hashes
and reject tampered/missing notice or license text files.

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
- `bundle.gatewayHostProgram`: path
  (`ProxyBot.app/Contents/Resources/bin/proxybot`),
  `kind=bundled-lite-cli-sidecar`, bytes, SHA-256 and `executable=true`;
- signing status and booleans (Preview:
  `unsigned-preview-not-notarized`, `unsigned=true`, `notarized/stapled/gatekeeper=false`);
- macOS arm64 artifact and the separate Windows compile-boundary status
  (`artifact=null`, `signing=unsigned-not-configured`);
- license/notice hashes, inventory/SBOM hashes and license-file hashes,
  including `unknownLicensePackages`, `unknownRegistryPackages`,
  `unknownRunePackages` and `noticeRequiredPackages` copied from the
  lock-derived inventory (D3 snapshot currently 254/253/1/54; never hardcoded
  constants);
- archive name/bytes/SHA-256 and every packaged file's path/bytes/SHA-256.

Packaging refuses output under `minimal/`, `desktop/artifacts/` or `crates/`
and refuses a non-empty output directory. Verification rejects forbidden
`proxybot-min`, `minimal/`, installer, CA key, capture/history, peer, rules and
profile entries. It requires the archive's regular-file set to equal the
manifest `files` list exactly; rejects extra unlisted files, missing manifest
files, duplicate entries, symlinks, hardlinks, non-regular entries, absolute or
traversal paths, and checks that archive name and `previewNumber` are derived
from the tag. No historical artifact or Lite binary/CA/rules/profile is copied
into the package.

MIN-53 packaging requires the explicit arm64 minimal CLI sidecar (production
packaging fails without `--gateway-host-program`; a synthetic fixture is
accepted only in the contract-test fake mode). The deterministic tar keeps the
sidecar executable mode `0755`. Verification requires the sidecar manifest
metadata and manifest `files` record to agree, and rejects a missing,
non-executable, non-arm64/Mach-O, hash/bytes-mismatched, wrong-kind,
fixture-in-production or untracked sidecar. The ad-hoc bundle signature is
applied after the sidecar copy; `codesign --verify --deep --strict` verifies
the sealed sidecar and a tampered sidecar fails verification (real packaged
evidence in `docs/status/evidence/min53/`). The community artifact policy
independently verifies the sidecar metadata, tar executable mode, app bytes/
hash and arm64 Mach-O header.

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

### 4.2 Stable requirements and unconditional fail-closed gate

Stable macOS artifacts would require all of the following, with real receipts
from a later dedicated signing pipeline:

1. Developer ID Application signing.
2. Hardened runtime.
3. `codesign --verify` success.
4. Apple notarization status `Accepted`.
5. Stapled ticket validation.
6. Gatekeeper acceptance on a clean external Mac (separate machine evidence).

The stable workflow (`desktop-stable-release.yml`) is deliberately **only an
unconditionally failing gate** in this skeleton:

- It validates the stable tag/version/commit and checks the presence of the six
  required CI secret **names** plus macOS tools at step level, but it has no
  build, signing, notarization, upload or Release-publish action, no
  `contents: write`, no `action-gh-release` and no secrets outside the preflight
  step.
- The mutable `vars.DESKTOP_STABLE_SIGNING_EVIDENCE` bypass was removed. There
  is no evidence-JSON input to the workflow. The final step invokes
  `stable-gate` without evidence and always fails closed.
- `stable-gate`, `package --channel stable` and `verify --channel stable` are
  unconditionally `STABLE_GATE_BLOCKED` in this skeleton. A hand-written
  all-true JSON, a receipt-shaped JSON for another tag/commit/artifact, or any
  self-attested evidence is never accepted; there is no stable PASS path.
- The packager does not read, validate or trust a supplied evidence file; the
  test suite explicitly verifies that all-true JSON and other-commit/
  other-artifact receipts fail through `stable-gate`, `package` and `verify`.
- `desktop_release_inventory.py --require-clear` also fails while unknown
  license/notice packages exist (D6-E snapshot currently 8: 7 registry crates
  with no shipped license text plus `rune-a11y`; Preview workflow runs this gate
  before package/publish and fails closed).
- Until a real codesign/notarytool/stapler/Gatekeeper chain is implemented and
  actually executed against the artifact, every stable path stays blocked. This
  skeleton contains none of that signing chain.

The seven secret names are mapped only on the preflight step:

- `DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64`
- `DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD`
- `DESKTOP_MACOS_KEYCHAIN_PASSWORD`
- `DESKTOP_APPLE_NOTARY_KEY_ID`
- `DESKTOP_APPLE_NOTARY_ISSUER_ID`
- `DESKTOP_APPLE_NOTARY_KEY_P8_BASE64`
- optional `DESKTOP_MACOS_SIGNING_IDENTITY` (not required by the preflight)

The preflight checks environment-variable presence and tool names only; it
never prints secret values, reads unrelated local secrets or contacts Apple.
Readiness is not a signature, notarization, stapling or Gatekeeper receipt. Real
Apple credentials, notarization, stapling, Gatekeeper and clean-external-Mac
evidence remain **BLOCKED/UNKNOWN** in the current environment; no such receipt
has been created here.

## 5. Fake-tool regression (D6-D)

Run from the repository root:

```sh
bash .github/scripts/test-desktop-release-contract.sh
```

The test uses temporary git repositories, synthetic tags/commits, a minimal
synthetic arm64 Mach-O header fixture (plus x86_64/script negative fixtures) and
fake signing tools/environment only. It does not fetch Rune, sign, notarize,
call Gatekeeper, read real secrets, tag this repo or publish anything. `PASS=23`
currently covers (D6-E adds license/notice bundle and negative tests):

1. Bash/Python syntax for the new scripts.
2. Annotated Preview/stable tags with matching version/commit accepted;
   tag/branch commit mismatch, tag/manifest/lock version mismatch, malformed
   forms, lightweight tags and `minimal-v*` channel reuse rejected.
3. MIN-47 pin check (`--no-source`), deterministic inventory/SBOM; counts and
   package/component sets are compared against values independently derived
   from `desktop/Cargo.lock` (no 74/23/22/73 literals in scripts/tests);
   `rune-svg` is `MIT AND BSD-3-Clause`, `rune-text-fonts` is `MIT AND OFL-1.1`,
   `rune-a11y` is `UNKNOWN` with its third-party notice in both inventory and
   SBOM; 306 packages are traceable from collected crate/Rune texts and seven
   exact provenance entries, 1 UNKNOWN remains explicitly listed;
   `--require-clear` fails while UNKNOWN packages exist;
   negative tests reject malformed/wrong SPDX, missing crate text, unrecognized
   package, missing Rune BSD/OFL/A11y/root notices and tampered notice/hash
   files; generated `THIRD_PARTY_LICENSES.md`/`THIRD_PARTY_NOTICES.md`/`licenses/`
   are deterministic and included/verified in the package.
4. `package` requires an arm64 Mach-O executable and rejects x86_64 Mach-O and
   script fixtures; Preview bundle/archive/checksums/source manifest/license/
   SBOM inclusion; identical inputs produce byte-identical archive, sidecar and
   manifest.
5. Packaging refuses output under `minimal/`; stable `package`/`verify` are
   unconditionally blocked; hand-written all-true JSON and receipt-shaped JSON
   from another tag/commit/artifact are rejected by `stable-gate`, `package` and
   `verify`.
6. Tampered manifest source commit rejected; mutation tests reject archive
   checksum tamper, missing license/SBOM, forbidden Lite asset, extra unlisted
   file, symlink, hardlink, duplicate entry, traversal path, wrong bundle
   id/version, x86_64/malformed binary, previewNumber mismatch and archive-name
   mismatch after refreshing sidecar hashes where applicable; archive file set
   must exactly match the manifest.
7. Signing preflight: Preview unsigned, stable BLOCKED with missing secret
   names/tools, READY with names+fake tools, never prints secret values.
8. PyYAML workflow assertions: Preview tag trigger/arm64 target + explicit
   `--target`/fixed arm64 binary path/no `secrets.`/explicit unsigned prerelease;
   stable no `vars.` evidence bypass, no publish/`contents: write` and secrets
   only on the preflight step-level env; contract workflow has no secrets.

## 6. Blockers and non-claims

- **BLOCKED / NOT IMPLEMENTED:** D4-D5 productization, real `rune bundle`
  capability and a real Preview binary; clean-machine install/launch/upgrade/
  uninstall; a real macOS arm64 Preview build; full external Mac validation.
  The arm64 target and Mach-O parser are enforced in the skeleton/tests, but no
  real arm64 build was run by this task.
- **BLOCKED:** Apple Developer ID credentials, real codesign/notarization/
  stapler/Gatekeeper receipts and clean external Mac evidence. The stable
  workflow is unconditionally fail-closed with no evidence bypass/PASS path and
  the current skeleton publishes nothing.
- **UNKNOWN:** Rune Windows x64 bundle capability; no Windows Preview artifact
  or Windows real runtime evidence exists. Windows signing is separately
  recorded as `unsigned-not-configured`.
- **UNRESOLVED (current):** 1 license/notice package remains `UNKNOWN`:
  `rune-a11y@0.0.1`. D6-F resolved the seven text-less registry crates from
  pinned `.crate`/upstream provenance; D6-I pinned AccessKit commits and
  kurbo 0.8.3 license texts while keeping `rune-a11y` UNKNOWN because Chromium
  upstream revision and the complete Chromium-derived file boundary are not
  verifiable. D6-L's owner-approved community policy allows this single UNKNOWN
  only for the unsigned community Preview when all required texts, RUNE-A11Y
  notice, registry notices and SBOM are bundled and hash-verified. Strict
  `--require-clear` without that policy, and stable/commercial mode, remain
  fail-closed. All collected texts/hashes are an engineering notice bundle, not
  legal advice or legal clearance.
- **D3 SYNCED / FUTURE LOCK DRIFT:** `main` now includes MIN-34/D3 at
  `b498080`; this branch merged it and regenerated inventory/SBOM/evidence
  against lock SHA-256 `d564d837...` (307 packages). Counts are lock-derived at
  generation time; any future lock/pin change must regenerate and re-evidence.
- **BLOCKED:** physical iPhone/Android/desktop WireGuard Gateway acceptance per
  MIN-24 remains separate; this Desktop Preview skeleton is not a substitute
  and no physical device was tested.
- **NOT DONE:** MIN-38 issue Done, any tag/Release/GA, MIN-26 default switch,
  MIN-23/MIN-24 blocked gates. The supervisor merged and pushed the reviewed
  skeleton to `main`; no tag or Release was created.

This D6-A/B/C skeleton and D6-D fake-tool evidence were accepted and merged
to `main`. Real signing, release publication and productization remain blocked
and keep MIN-38 In Progress.


## 7. D6-E — License/notice closure implementation (accepted on main)

- **Branch / base:** `claude/pb2-d6e-license-closure` at
  `.agents/worktrees/claude-pb2-d6e-license-closure`, based on `main@37f28ea`;
  accepted into `main` at `738d15d`. The implementation work did not modify
  tags, Releases or `desktop/src/**`,
  `desktop/tests/**`, D4 traffic evidence, `minimal/` release flow or MIN-23
  accepted files.
- **Generator:** `.github/scripts/desktop_release_inventory.py` (schema 2)
  reads `desktop/Cargo.lock`, `desktop/Cargo.toml`/`Cargo.git.toml`,
  `desktop/rune-pin.json`, `cargo metadata --locked --offline`, local fetched
  registry `.crate` archives (or extracted source fallback), and the pinned
  Rune git checkout via read-only git objects. It records every locked package's
  normalized/raw SPDX, source, checksum, repository, direct flag and
  release-graph flag; LF-normalizes/sorts/SHA-256-hashes all license/notice
  texts; emits `THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json`,
  `THIRD_PARTY_LICENSES.md`, `THIRD_PARTY_NOTICES.md`, `LICENSE` and
  `licenses/` (byte-verified pinned copies plus deduplicated normalized
  `licenses/texts/<sha256>.txt`).
- **Traceability:** 307 lock packages = 50 Rune git + 254 registry + 3
  workspace/local; 306 traceable; 1 UNKNOWN (`rune-a11y`); 202 unique
  normalized texts; 211 bundle files; 6 pinned
  license copies verified against pin and pinned checkout. `--require-clear`
  requires zero UNKNOWN, `clear_for_release=true`, every package `traceable`
  with valid license and collected text/notice files; the Preview workflow runs
  `cargo fetch --locked` and `--require-clear` in supply-chain and build jobs
  before package/publish, failing closed while 1 UNKNOWN remains.
- **Rune obligations preserved:** `rune-svg` MIT AND BSD-3-Clause,
  `rune-text-fonts` MIT AND OFL-1.1 with Inter/IBM Plex Mono, root Rune LICENSE
  and THIRD_PARTY_NOTICES, all six recorded pinned copies verified; `rune-a11y`
  remains UNKNOWN with AccessKit/Chromium/kurbo notice. Missing Rune
  BSD/OFL/A11y/root notice fails closed.
- **Packager/verifier:** `desktop_release_package.py` requires and copies
  generated `THIRD_PARTY_LICENSES.md`, `THIRD_PARTY_NOTICES.md` and recursive
  `licenses/`, records their SHA-256 in the manifest, and verifies inventory
  bundle hashes; all existing tag/arm64/Mach-O/archive/stable safety checks are
  preserved. Contract test `PASS=23` includes wrong SPDX, missing text,
  unknown package, missing Rune notices and tampered notice/hash negatives.
- **Not closed:** `rune-a11y` remains UNKNOWN and blocks `--require-clear` and
  Preview publication; no legal advice or legal clearance is claimed, no tag/
  Release/GA/Done status change, no real signing. Evidence: full generated
  bundle and MANIFEST under `docs/status/evidence/min38/d6e/`.

## 10. D6-L — Open-source community Preview distribution (current)

- **Branch / base / scope:** `dsh/pb2-d6l-community-release` at
  `.agents/worktrees/dsh-pb2-d6l-community-release`, based on
  `main@5e0fca8`. Only the inventory generator, contract test, Preview workflow,
  owner-approved open-source release policy/script, desktop README/release
  docs/checklist and D6-L report/evidence are changed. `desktop/src/**`,
  `minimal/**`, D6-K stable signing scripts/workflow, package/icon scripts and
  cmux Gateway docs are not modified.
- **Two modes:**
  - **strict / commercial:** `desktop_release_inventory.py --require-clear`
    without a community policy keeps the existing zero-UNKNOWN requirement and
    fails closed on `rune-a11y`. Stable `desktop-vX.Y.Z` / D6-K optional signed
    dry-run remain credential-gated/separate and never publish.
  - **open-source-community Preview:** explicit
    `--require-clear --community-release-policy
    .github/scripts/desktop_community_release_policy.json` (plus
    `desktop_community_release_policy.py validate-policy` / `verify-artifact`)
    permits exactly one pinned, owner-approved `rune-a11y@0.0.1` UNKNOWN only
    with notice preservation. It does not pass strict `--require-clear`,
    rewrite `licenseStatus`/`license`, remove the UNKNOWN from inventory/SBOM,
    or invent an SPDX/legal conclusion.
- **Owner policy:** `.github/scripts/desktop_community_release_policy.json` is
  owner-approved for the open-source community unsigned Preview; its SHA-256 is
  hard-pinned (`d7bb7017…`). It pins lockfile hash, Rune rev, desktop version,
  allowed UNKNOWN, required AccessKit/kurbo/Chromium license text hashes,
  required raw Rune/License/notice bundle hashes, required release files, and
  release constraints (`unsigned=true`, signed/notarized/stapled/gatekeeper/
  appleTrustClaim/appStore/stableAllowed=false, appleCredentialsRequired=false).
  Missing, tampered, wrong-version or stale policy fails closed.
- **Notice-preserved bundle:** the generator always includes the verified
  AccessKit MIT/Apache/Chromium texts and kurbo MIT/Apache texts in the
  `rune-a11y` licenseFiles and generated `licenses/texts/<hash>.txt` bundle,
  while `rune-a11y` stays `UNKNOWN` and `clear_for_release=false`. The community
  artifact verifier requires the archive to contain (both top-level and inside
  `ProxyBot.app/Contents/Resources/`) those full texts, the `RUNE-A11Y` notice,
  Rune root license/notice/font/SVG copies, registry notices/license texts,
  `THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json` and
  `RELEASE-STATUS.txt`, with hashes and the SBOM's UNKNOWN state verified.
- **Preview workflow:** `.github/workflows/desktop-preview-release.yml` remains
  tag-only `desktop-v*-preview.*`, arm64/Mach-O, bundle/icon/checksum/SBOM and
  unsigned Preview only. It validates the community policy, runs the strict
  `--require-clear` gate with the explicit community policy in both supply-chain
  and build jobs, verifies the packaged artifact with the community policy
  script before upload, and re-verifies it before publishing a GitHub
  **prerelease** titled/labelled unsigned/not-notarized. It references no
  Apple secrets, does not sign/notarize, does not label unsigned as signed or
  stable, and never publishes a stable/GA Release. The release body states
  open-source community Preview, not App Store, no Apple/Gatekeeper/Apple-trust
  claim, checksum/install/source-build docs and `rune-a11y` UNKNOWN.
- **User documentation:** `desktop/README.md`, `docs/desktop-release-notes.md`
  and the Desktop section of `docs/release-checklist.md` give download,
  SHA-256 verification, install/first-launch Gatekeeper limitation, removal,
  source-build alternative, notice/license policy and no-App-Store/no-Apple-trust
  statements. D6-L evidence/report are committed under
  `docs/status/evidence/min38/d6l/` and the D6-L status report.

## 11. MIN-53 — Bundled Gateway CLI sidecar and packaged-App control

- **Root cause fixed:** the packaged Desktop App had no injected minimal CLI
  sidecar and Finder launches had no `PROXYBOT_GATEWAY_HOST_PROGRAM`, so
  `gateway_control_provider` returned the typed host-not-configured error.
- **Build/package:** the Preview workflow builds the arm64 minimal CLI with
  `--manifest-path minimal/Cargo.toml --target-dir desktop/target` and passes
  `desktop/target/aarch64-apple-darwin/release/proxybot` to the packager. The
  packager embeds it at `ProxyBot.app/Contents/Resources/bin/proxybot` (tar
  mode `0755`), records `bundle.gatewayHostProgram` path/kind/bytes/SHA-256/
  executable in the manifest, includes it in `files`, ad-hoc bundle signing and
  community policy verification; missing/non-executable/wrong-arch/hash-bytes
  /kind/metadata/files-record negatives fail closed. Production requires an
  explicit arm64 sidecar; the synthetic fixture exists only behind the
  contract-test fake mode (`D6H_ALLOW_FAKE_ADHOC=1`), never in the workflow.
- **Resolver:** `desktop/src/engine_backend.rs` uses a usable explicit
  `PROXYBOT_GATEWAY_HOST_PROGRAM` override first, otherwise
  `ProxyBot.app/Contents/Resources/bin/proxybot` relative to the current app
  executable. Only a development build without either returns the diagnostic
  typed host-not-configured error. Resolver unit tests cover env/bundled
  priority and invalid/missing/non-executable fallback.
- **Real control behavior:** the real packaged arm64 App launched through
  LaunchServices with no `PROXYBOT_GATEWAY_HOST_PROGRAM` shows real WireGuard
  Release Candidate Start/Stop outcomes through the bundled sidecar. Real
  daemon state/pid/command prove the bundled path; Stop removes the daemon
  state, handoff key and frees its UDP port; App exit releases the profile lease
  and loopback ports. The daemon is detached by design (it remains after the
  Start App exits) and is stopped by the Stop action; no daemon/app remains
  after the evidence sequence. No peer state returns the real peer-state error
  with a Setup hint. SingBox Beta as non-root without external sing-box returns
  the concise actionable root/external-sing-box message (not host-not-
  configured); no root/TUN/pf/sing-box or self-elevation is claimed.
- **Evidence:** real package archive built in a temp dir
  (SHA-256 `ea1747e8…`), packager verify/community policy PASS, no fake ad-hoc
  mode, `codesign --verify --deep --strict` PASS and tampered-sidecar rejection
  rc 1; per-scenario LaunchServices trees/status/PNG/logs, real package summary
  and MANIFEST are under `docs/status/evidence/min53/`. Contract suite PASS=34
  (was 30), desktop tests 42+4 PASS, clippy `-D warnings` PASS, minimal arm64
  check PASS. No tag/Release/push/Linear/main change; published `preview.3`
  predates this fix and must be rebuilt/republished by a separate owner step.

## 12. MIN-96 — Bundled GPL-3.0 sing-box, runtime manifest and source offer

**Status:** engineering implementation in source; CI runtime build and real
packaged-artifact acceptance are **UNVERIFIED/BLOCKED** in this worktree, and
legal review of the GPL-3.0 distribution path is **BLOCKED**. The MIN-53
section above describes the historical `PROXYBOT_GATEWAY_HOST_PROGRAM`
resolver; MIN-96 supersedes that ordinary path (see below).

### Bundle layout

`ProxyBot.app/Contents/Resources` now contains:

| Path | Content |
| --- | --- |
| `bin/proxybot` | ProxyBot Lite CLI gateway host sidecar (supervisor + WireGuard daemon + capture/CA services); MIT |
| `bin/sing-box` | pinned unmodified sing-box `1.14.4` (tag `v1.14.4`, commit `c005f35300ce76427dc285481ec5695f5b179cd2`, Go `1.26.10`, tags `with_gvisor,with_quic`); **GPL-3.0-only** |
| `runtime/bundled-runtime.manifest.json` | schema 1; per component name/kind/version/revision/buildTags/arch/sha256/bytes/path/executable/license |
| `licenses/SING-BOX-GPL-3.0.txt` | full GPL-3.0 text |
| `licenses/SING-BOX-NOTICES.md` | attribution index (Go module notices carried by corresponding source) |
| `licenses/SING-BOX-SOURCE-OFFER.md` | exact upstream source/build/source-archive instructions |

The CA certificate/key are generated in the leased profile at runtime and the
CA HTML page is compiled in with `include_str!`; there are no separate CA
template files to bundle. The source pin is
`desktop/runtime/bundled-runtime.pin.json`; the checker/generator is
`desktop/scripts/check_bundled_runtime.py`; the Rust model/validator is
`desktop/src/bundled_runtime.rs`.

The gateway host sidecar is the Lite CLI binary, so its reported
`proxybot --version` tracks `minimal/Cargo.toml` (currently `2.3.0`), not the
Desktop package version (`0.0.2`). The runtime pin records that explicit
version with `versionSource: minimal-package`; `validate_pin` fails if the pin
and `minimal/Cargo.toml` drift. The runtime manifest and packaged-artifact
verification compare the sidecar against this pinned version.

### Runtime resolution/validation (ordinary Desktop path)

- Components are resolved relative to the executable:
  `Contents/MacOS/ProxyBot` -> `Contents/Resources/bin/proxybot` and
  `Contents/Resources/bin/sing-box`, manifest at
  `Contents/Resources/runtime/bundled-runtime.manifest.json`.
- Before Gateway control/doctor/start, `bundled_runtime.rs` validates the
  manifest (schema/required components/unsafe-path rejection), presence and
  regular-file type, executable mode, platform/arch and arm64 Mach-O header,
  license text/source-offer files, byte size and SHA-256, then runs
  `proxybot --version` / `sing-box version` and checks exact version,
  revision and required build tags.
- Any failure maps to `CoreError`/`BridgeBackendError` beginning with the
  MIN-94 copy `安装不完整，需要修复安装。` plus technical detail; it never
  tells the user to install/find an external program. The ordinary path no
  longer reads `PROXYBOT_SINGBOX_PROGRAM`, `PROXYBOT_SINGBOX_BIN`,
  `PROXYBOT_GATEWAY_HOST_PROGRAM` or `PATH`; the engine doctor receives the
  validated bundled sing-box path explicitly instead of letting the engine
  search external locations.
- Explicit `RuntimeOverrides` (test fixtures only) can inject fake host/sing-box
  programs; they are not read from environment/settings/UI. `EngineBackend`
  tests use them for the fake backend; production `EngineBackendOptions::new`
  leaves them empty.
- `EngineBackend::stop_service` stops both Gateway transports (ignoring only
  not-running errors), releases listeners/CA/lease via the resource guard,
  preserves `options` for Reconnect, and returns Gateway stop failures.
- MIN-99 wiring: capture open applies persisted `RulesPresets` content-mode to
  the shared `Rules`; snapshots refresh the content-mode switch; SingBox start
  validates presets via `gateway_start_inputs` and passes
  `block_quic`/`devices`, WireGuard start validates via `apply`; a malformed
  preset fails the start with `规则预设无法生效：…`. The HTTP proxy picks up a
  saved `content_mode` change on the next snapshot/refresh, while gateway
  `block_quic`/device-scope changes take effect on the next start (existing UI
  toast states this).

### Packaging and verification (fail closed)

- Production `desktop_release_package.py package` now requires
  `--gateway-host-program`, `--singbox-program`, `--runtime-manifest` and
  `--singbox-source-archive`; missing any of them fails before packaging.
  The runtime manifest must equal the manifest regenerated from the actual
  copied binaries and pin; version/arch/Mach-O/executable/SHA-256 are
  re-validated.
- `release-manifest.json` adds `bundle.singboxRuntime` and
  `bundle.bundledRuntime` (manifest path + SHA-256, platform/arch, component
  version/revision/buildTags/arch/sha256/bytes/bundle path/license, source
  archive name/sha256/bytes/revision/upstream/kind, source offer path) and
  `licenses.bundledRuntimeLicenseFiles`. `bundle.gatewayHostProgram` remains
  for the MIN-53 sidecar contract.
- `verify` requires the extracted sing-box/sidecar arm64 Mach-O, runtime
  manifest, GPL/notice/source-offer files and the corresponding-source archive
  next to the artifact; it cross-checks release-manifest metadata, embedded
  runtime manifest, manifest file records and actual bytes/hashes. Removing
  any component/manifest/source or tampering bytes fails verification.
- Contract-test fake mode (`D6H_ALLOW_FAKE_ADHOC=1`) may synthesize
  contract-test-only fixtures for sing-box/source/runtime manifest; production
  package/verify reject fixture kinds and require real pinned components.
- `.github/workflows/desktop-preview-release.yml` adds Go `1.26.10` setup, a
  step that fetches sing-box tag `v1.14.4`, verifies commit
  `c005f353…`, builds the arm64 binary with `with_gvisor,with_quic` and
  creates `sing-box-1.14.4-source.tar.gz` via `git archive`, then runs
  `check_bundled_runtime.py pin` + `generate` and passes all four inputs to the
  packager. The source tarball is uploaded with the Preview artifacts and
  published next to the app archive (not inside the app tar).
- Local package-mode gate scripts (MIN-53/55/65, D6-G/D6-J) were updated to
  accept `--singbox-program` and `--singbox-source-archive` and to generate the
  runtime manifest before packaging. They remain manual/evidence gates and
  require those real pinned inputs in local-package mode; no local release
  packaging was run in this worktree.

### Verification executed for MIN-96

- `cargo test --locked --manifest-path desktop/Cargo.toml bundled_runtime`
  (10 passed), `gateway_host_resolution_tests` (7 passed),
  `d5_runtime_tests` (7 passed), and the full desktop suite after integration
  (163 + 8 passed on the integrated tree).
- `python3 -m py_compile` for the packager and runtime checker; contract test
  with fake fixtures `bash .github/scripts/test-desktop-release-contract.sh`
  PASS=38 (temp-dir synthetic fixtures only; **not** a real release build).

### BLOCKED / not verified (explicit)

- Real CI sing-box build/source archive generation (workflow step added but not
  executed here; Go module build flags/revision output need first CI run).
- Real packaged macOS artifact containing bundled sing-box (no local release
  build/packaging; no downloaded CI artifact existed at this change).
- Real-device Gateway/transparent-gateway validation with the bundled sing-box.
- Qualified legal review / GPL compliance sign-off (BLOCKED; see
  `docs/legal/sing-box.md`). Nothing in this document or the UI claims legal
  clearance.
