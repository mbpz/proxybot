# MIN-38 (PB2-D6) — Desktop Preview release CI/contract skeleton

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-d6-desktop-release` at
  `.agents/worktrees/dsh-pb2-d6-desktop-release`; accepted into `main` by
  fast-forward at `80d685c`.
- **Base / D3 sync:** original `main@02c2875a24a000de7d73465bea57f13af7d1c04a`; branch merged `main@b498080ba06faa88ce727d4b744e80189de0e6cf` (MIN-34/D3 accepted and merged) for the final lock.
- **Status:** **D6-A/B/C engineering skeleton + D6-D fake-tool regression
  complete; NOT A RELEASE.** D3/MIN-34 is merged on main; leaves D4-D5,
  real Desktop Preview/install, Apple signing/notarization/Gatekeeper, Windows
  runtime and physical-device gates open. The supervisor accepted and merged
  the hardened skeleton; MIN-38 remains **In Progress** until those gates exist.
- **Review follow-up:** commit `50fe86c` remains unchanged (not amended).
  `894a996` resolves the five supervisor blockers without adding any
  release/signing bypass; `80d685c` syncs the D3-final lock evidence.
- **Isolation:** MIN-38 changes remain confined to its own new scripts/
  workflows/contract/tests/evidence and report. The branch merged `main@b498080`,
  which brings the already-accepted MIN-34/D3 `desktop/` changes as upstream
  input; MIN-38 did not edit those existing files. The `minimal/` release flow
  (including `minimal-v2.1.1`) and MIN-23 scripts remain untouched. The
  implementation work made no Linear, tag, Release or MIN-26 default-switch
  change and did not update or push main; the supervisor merged and pushed the
  accepted skeleton.

## 1. Deliverables

| D6 | Deliverable |
| --- | --- |
| A | `.github/scripts/validate-desktop-release-tag.sh`; channel/tag/generation mapping in `docs/desktop-release-contract.md` §1 |
| B | `.github/scripts/desktop_release_inventory.py`; `.github/scripts/desktop_release_package.py`; `.github/scripts/desktop-signing-preflight.sh`; `.github/workflows/desktop-preview-release.yml`; `.github/workflows/desktop-release-contract.yml`; contract §2–3 |
| C | `.github/workflows/desktop-stable-release.yml`; unconditional `STABLE_GATE_BLOCKED` in stable-gate/package/verify (no evidence JSON bypass); preflight name/tool check; contract §4 |
| D | `.github/scripts/test-desktop-release-contract.sh`; deterministic fake Preview evidence under `docs/status/evidence/min38/` |
| Review | this report, `docs/status/evidence/min38/blockers.txt`, `docs/status/evidence/min38/MANIFEST.sha256` |

No pre-existing repository file outside this MIN-38 change set was edited. The
follow-up commit modifies only files introduced by the earlier MIN-38 commit;
its SHA is reported in the handoff message (base is the immutable commit shown
above).

## 2. D6-A — Tag/version/source contract

- Desktop is an independent namespace: Preview
  `desktop-vX.Y.Z-preview.N` (N positive, no leading zero) and stable
  `desktop-vX.Y.Z`. Lite continues `minimal-v*`; the validator explicitly
  rejects `minimal-*`, and the historical `minimal-v2.1.1` tag/assets are
  neither consulted nor moved.
- The validator requires an annotated tag, existing tag ref, full peeled commit
  equal to the expected checked-out commit, and tag version equal to both
  `desktop/Cargo.toml` `package.version` and the matching
  `proxybot-desktop-spike` version in `desktop/Cargo.lock`. It rejects
  lightweight tags, malformed formats, missing/wrong version tags and
  tag/version/commit mismatches.
- The contract records the release-time mapping rule
  `planning generation -> immutable tag -> peeled commit` in the issue and
  Release note. ProxyBot 2.0 is a planning product-generation name, not a tag:
  planned Preview `desktop-v2.0.0-preview.N` and stable `desktop-v2.0.0` are
  **not created**; the current locked package is still `0.0.1`. Historical
  `minimal-v2.1.1` stays on the Lite channel and is not mapped to Desktop.

## 3. D6-B — Preview workflow, bundle and source inventory

### Workflow

`desktop-preview-release.yml` triggers only on `desktop-v*-preview.*` tag
pushes and runs:

1. `validate`: full-history checkout, tag/version/commit validator, preview
   channel assertion.
2. `supply-chain`: checkout the validated commit, run the existing MIN-47
   `desktop/scripts/check_rune_pin.py --no-source`, generate deterministic
   inventory/SBOM and upload `desktop-supply-chain`.
3. `build-macos` (`macos-latest`): checkout/HEAD equals validated commit, stable
   Rust + `rustup target add aarch64-apple-darwin`, pin check, `cargo build
   --release --locked --target aarch64-apple-darwin --manifest-path
   desktop/Cargo.toml`, inventory, unsigned Preview preflight, package/verify,
   upload `desktop-preview-macos-arm64`.
4. `windows-compile-boundary` (`windows-latest`): checkout/HEAD equals
   validated commit and `cargo check --locked --manifest-path
   desktop/Cargo.toml`; uploads only `windows-status.txt` with
   `COMPILE_ONLY_NO_PREVIEW_ARTIFACT`.
5. `publish-preview`: checkout/tag commit re-check, download Preview and
   Windows-boundary artifacts, re-run Preview verification, re-check tag, then
   publish a prerelease titled/body-labelled **UNSIGNED, NOT NOTARIZED**.

The Preview workflow contains **no `secrets.` reference** and no signing,
notarization or Gatekeeper step. Its macOS job adds the `aarch64-apple-darwin` Rust target and builds with an
explicit `--target aarch64-apple-darwin`; the fixed binary path is
`desktop/target/aarch64-apple-darwin/release/proxybot-desktop-spike`. The
packager/verifier require a thin 64-bit little-endian arm64 Mach-O executable
and reject x86_64 Mach-O, scripts and malformed headers. The packaged app uses
the canonical Desktop identity below. When D4-D5 renames the package/binary,
that path and the workflow must change together (recorded as an open transition
in the contract). No real arm64 build was executed by this task.

### Pinned Rune / license inputs reused

Read-only current inputs after merging D3 final: Rune git
`https://github.com/anomalyco/rune` at
`fe9b5cfd5409a32d66958d3ecad4645197ae2c75`, 39 active crates, 11 features,
7594 verified blobs, six recorded license/notice texts, `Cargo.lock` SHA-256
`d564d837f67269c3441fa715d3c9be9b9555a9ff4951a5151ae86ac1541b3ead`
(307 packages: 50 Rune git, 254 registry, 3 local packages
`proxybot-desktop-spike`/`proxybot-core`/`proxybot-engine`; no `sing-box`, no
`psychoscript`, no Rune path/patch). The two first-party path crates declare MIT
in their manifests and are validated as local workspace packages; `minimal/`
has no Rune dependency.

`desktop_release_inventory.py` verifies these read-only inputs and emits
deterministic outputs. **Counts are derived from `desktop/Cargo.lock` and the
inputs, not fixed constants:** package/registry/workspace/Rune-git/SBOM/
notice/UNKNOWN counts and package sets are compared against the current lock;
there are no 74/23/22/73 literals in the scripts or tests. Current D3-final
snapshot:

- `THIRD_PARTY_INVENTORY.json` — schema 1, 307 locked packages, 50 Rune git,
  254 registry, 3 workspace/local packages, 6 recorded license files, 54
  notice-required packages, **254 UNKNOWN license/notice packages** (253
  registry transitivity unknowns plus `rune-a11y`).
- `THIRD_PARTY_SBOM.cdx.json` — CycloneDX 1.5, 306 components (root excluded),
  253 registry unknowns, `rune-a11y` unknown; first-party local crates MIT;
  per-package license expressions and notice files are recorded; no `sing-box`.
- License files (hashes verified): `RUNE-LICENSE.txt`,
  `RUNE-THIRD_PARTY_NOTICES.md`, `Inter-LICENSE.txt`,
  `IBMPlexMono-LICENSE.txt`, `RUNE-A11Y-THIRD_PARTY_NOTICES.md`,
  `RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt`.

License modeling is no longer blanket Rune MIT:

- 47 explicit audited Rune MIT packages carry Rune workspace MIT plus the Rune
  root third-party notice; an unrecognized Rune package becomes `UNKNOWN`.
- `rune-svg` = `MIT AND BSD-3-Clause` with the pinned BSD-3-Clause notice.
- `rune-text-fonts` = `MIT AND OFL-1.1` with pinned Inter and IBM Plex Mono
  texts.
- `rune-a11y` = `UNKNOWN`, carrying AccessKit (Apache-2.0 OR MIT), Chromium
  BSD-style and kurbo (Apache-2.0 OR MIT) third-party notice obligations.
- first-party local `proxybot-core`/`proxybot-engine` = MIT from their crate
  manifests; `tokio` = MIT; any local crate not explicitly MIT becomes `UNKNOWN`.
- `inventory --require-clear` fails while any UNKNOWN license package exists;
  stable is independently and unconditionally blocked.

The D3 final lock has been synced and re-evidenced from `main@b498080`; any
future lock/pin changes require regenerating inventory/SBOM/tests/evidence
again. Do not reuse this snapshot for a different lock.

**Gate boundary:** the workflow reuses MIN-47's pin checker and lock/
git-source/license shape checks. The full
`desktop/scripts/git-source-gate.sh` clean git-source fetch/build gate was
**not re-run by D6** (it needs a clean Cargo home and network/proxy). The
existing MIN-47 report records its clean git-source PASS; it remains a separate
prerequisite and is not replaced or weakened by the `--no-source` fast check.
The pin checker was separately run locally against the pinned checkout
(7594 blobs/39 crates/6 licenses; evidence
`pin-check-local-checkout.txt`).

### Preview package

`desktop_release_package.py package` accepts an existing binary, validates the
tag/version/commit/channel and desktop version, and creates:

- `ProxyBot.app` with bundle id `com.proxybot.desktop`, executable
  `Contents/MacOS/ProxyBot`, `CFBundleName=ProxyBot`,
  `CFBundleDisplayName=ProxyBot Preview`, version from tag/Cargo in both
  `CFBundleShortVersionString` and `CFBundleVersion`, and
  `LSMinimumSystemVersion=13.0`;
- app Resources and archive top level containing root `LICENSE`, Desktop
  `THIRD_PARTY_NOTICES.md`, pinned license files, deterministic
  inventory/SBOM, and `RELEASE-STATUS.txt`;
- `proxybot-desktop-<version>-preview-macos-arm64.tar.gz` (current synthetic
  name `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`), its `.sha256`
  sidecar and `release-manifest.json` (release/source/bundle/signing/platforms/
  licenses/archive/files; all file bytes+SHA-256; Windows compile-only entry;
  preview number in the tag/manifest).

The packager requires a minimal header-valid arm64 Mach-O executable fixture
for tests, never a script; x86_64 Mach-O and scripts are rejected. Archives use
sorted paths, mtime=0, uid/gid=0, empty user/group and gzip mtime=0. Two
identical fake inputs produced byte-identical archive, sidecar and manifest.
Output under `minimal/`, `desktop/artifacts/` or `crates/` and non-empty output
directories are refused. Verification rejects forbidden Lite/profile/CA/capture
entries, extra unlisted archive files, missing manifest files, symlinks,
hardlinks, non-regular entries, duplicate entries, absolute/traversal paths,
and checks archive name and previewNumber against the tag. No historical
artifact is copied.

### Windows x64 boundary

Windows x64 is **compile-only** in this skeleton. No Windows Preview artifact,
runtime/window, installer or signing is produced. The manifest records
`artifact=null`, `status=compile-boundary-only-not-a-preview-artifact`,
`signing=unsigned-not-configured`; Rune's real Windows `bundle` capability is
**UNKNOWN**. MIN-47's Windows result was also compile-only.

## 4. D6-C — Unsigned Preview and unconditional fail-closed stable gate

- Preview manifest status is `unsigned-preview-not-notarized` with
  `unsigned=true`, `notarized=false`, `stapled=false`, `gatekeeper=false` and
  no signing evidence. `RELEASE-STATUS.txt` says `UNSIGNED PREVIEW`; workflow
  Release title/body explicitly say **UNSIGNED, NOT NOTARIZED**. No Preview
  path reads Apple secrets or calls codesign/notarytool/stapler/spctl.
- `desktop-stable-release.yml` is an **unconditional failing gate** in this
  skeleton. It validates the stable tag and checks step-scoped presence of the
  six required secret names plus optional signing identity and required macOS
  tool names, then invokes `stable-gate` **without any evidence input**. It has
  no build, signing, notarization, upload or publish action, no
  `contents: write`, no `action-gh-release` and no `vars.` input.
- The previous `vars.DESKTOP_STABLE_SIGNING_EVIDENCE` bypass and all
  self-attestation logic were removed. `stable-gate`, `package --channel
  stable` and `verify --channel stable` now unconditionally emit
  `STABLE_GATE_BLOCKED`. A hand-written all-true JSON or receipt-shaped JSON for
  another tag/commit/artifact is never read or accepted; there is no stable
  PASS path. The tests explicitly exercise all three entry points.
- Secrets are mapped **only** on the preflight step:
  `DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64`,
  `DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD`,
  `DESKTOP_MACOS_KEYCHAIN_PASSWORD`, optional
  `DESKTOP_MACOS_SIGNING_IDENTITY`, `DESKTOP_APPLE_NOTARY_KEY_ID`,
  `DESKTOP_APPLE_NOTARY_ISSUER_ID`, `DESKTOP_APPLE_NOTARY_KEY_P8_BASE64`.
  The preflight checks presence only, prints no values, reads no unrelated
  local secrets and never contacts Apple. Readiness is not a signing or
  notarization receipt.
- `inventory --require-clear` fails while any license/notice package is
  UNKNOWN (D3 snapshot currently 254: 253 registry plus `rune-a11y`). This is
  independent of the stable gate's unconditional block.
- Real Apple credentials, codesign, notarization, stapler, Gatekeeper and clean
  external Mac evidence remain **BLOCKED/UNKNOWN**. No receipt/evidence was
  fabricated or set; no real stable path exists in this skeleton.

## 5. D6-D — Fake-tool regression results

Command:

```sh
bash .github/scripts/test-desktop-release-contract.sh
```

Result: **PASS=20** (`docs/status/evidence/min38/contract-test.txt`). It uses
temporary git repos, synthetic tag/commit, a minimal synthetic arm64 Mach-O
header fixture plus x86_64/script negative fixtures, and fake tools/environment
only. It performs no real network signing/publishing and reads no real secrets.
Coverage:

- shell `bash -n` and Python `compile` for all new scripts;
- annotated Preview/stable tag acceptance; commit mismatch, wrong/missing
  version, malformed formats, Lite `minimal-v*` reuse and lightweight tags
  rejected; Cargo.toml/lock version mismatch rejected;
- existing `check_rune_pin.py --no-source`, deterministic inventory/SBOM;
  counts/package sets compared with values independently derived from
  `desktop/Cargo.lock` (no fixed 74/23/22/73 assertions); per-package Rune
  license/notice assertions (rune-svg MIT AND BSD-3-Clause, rune-text-fonts MIT
  AND OFL-1.1, rune-a11y UNKNOWN with notice); no sing-box;
- `inventory --require-clear` fails while UNKNOWN license packages exist;
- `package` rejects x86_64 Mach-O and script fixtures; Preview
  bundle/archive/checksums/source manifest/license/SBOM assertions; identical
  inputs produce byte-identical archive, sidecar and manifest;
- packaging refuses output under `minimal/`; stable `package`/`verify` are
  unconditionally blocked; hand-written all-true JSON and receipt-shaped JSON
  from another tag/commit/artifact are rejected by `stable-gate`, `package` and
  `verify`;
- tampered manifest source commit; archive mutations reject tampered checksum,
  missing license/SBOM, forbidden Lite asset, extra unlisted file, symlink,
  hardlink, duplicate entry, traversal path, wrong bundle id/version, x86_64
  Mach-O and malformed binary, previewNumber mismatch and archive-name mismatch
  with refreshed sidecar hashes where applicable; archive file set must match
  manifest exactly;
- signing preflight: preview unsigned, stable BLOCKED with missing
  names/tools, READY with fake names+tools, and no secret output;
- PyYAML semantic assertions: Preview tag trigger, arm64 target installation,
  explicit `--target aarch64-apple-darwin`, fixed arm64 binary path, no
  secrets, explicit unsigned prerelease; stable no `vars.`/evidence bypass, no
  publish or `contents: write`, secrets only in the approved step-level
  preflight env; contract workflow no secrets.

## 6. Evidence and commands

Evidence directory: `docs/status/evidence/min38/` with `MANIFEST.sha256`.

Key files:

- `contract-test.txt` — full PASS=20 regression output.
- `stable-negative.txt` — actual exit=1/`STABLE_GATE_BLOCKED` output for
  all-true JSON and other-commit/artifact receipts through stable-gate,
  stable verify and stable package.
- `pin-check-nosource.txt` / `pin-check-local-checkout.txt` — MIN-47 pin
  checker with no source and with the pinned local checkout (7594 blobs).
- `inventory-generation.txt`, `THIRD_PARTY_INVENTORY.json`,
  `THIRD_PARTY_SBOM.cdx.json` — deterministic generated inventory/SBOM.
- `fake-preview/release-manifest.json`, `archive-contents.txt`,
  `archive-sha256.txt`, `package.txt`, `verify.txt`, `RELEASE-STATUS.txt`,
  `fake-binary.txt` — synthetic Preview package evidence using a minimal
  synthetic arm64 Mach-O header fixture (not a runnable/production binary). The
  archive hash is recorded in `archive-sha256.txt`; the fake archive binary
  itself is not committed.
- `workflow-parse.txt` — PyYAML parse and Preview/stable boundary summary.
- `environment.txt`, `scope.txt`, `blockers.txt`, `MANIFEST.sha256`.

Reproduce locally:

```sh
python3 -I desktop/scripts/check_rune_pin.py --no-source
python3 -I desktop/scripts/check_rune_pin.py --rune-src "$HOME/.cargo/git/checkouts/rune-c9b805e9ed8a3730/fe9b5cf"
python3 .github/scripts/desktop_release_inventory.py --output-dir /tmp/min38-inventory
bash .github/scripts/test-desktop-release-contract.sh
(cd docs/status/evidence/min38 && shasum -a 256 -c MANIFEST.sha256)
```

No archive bodies, private keys, tokens, real secrets, signing receipts,
capture bodies, serial numbers or host absolute paths are committed in this
evidence.

## 7. Blockers / not claimed

| Item | Status |
| --- | --- |
| D4-D5 productization; real `rune bundle` / real Preview build, launch, install, upgrade, uninstall on clean environment | **BLOCKED / NOT IMPLEMENTED** (D3/MIN-34 is merged on main) |
| Full MIN-47 clean git-source fetch/build gate re-run in D6 | **NOT EXECUTED**; existing MIN-47 PASS is a separate prerequisite and workflow uses the fast pin check |
| Real Apple Developer ID credentials, codesign, notarization, stapler, Gatekeeper and clean external Mac evidence | **BLOCKED / UNKNOWN**; no forgery |
| Windows x64 Preview artifact, real runtime/window and Windows signing | **UNKNOWN / BLOCKED**; compile-only boundary recorded separately |
| 254 license/notice packages at D3 baseline (253 registry transitivity + `rune-a11y`) | **UNKNOWN**; `--require-clear` and stable blocked; not legal clearance |
| D3 final lock/package graph sync | **SYNCED** from `main@b498080`; 307 locked packages / 306 SBOM components, lock hash `d564d837...`; future lock changes require re-evidencing |
| Real arm64 Preview build | **NOT EXECUTED**; target/Mach-O enforcement is tested only with synthetic fixtures |
| Physical iPhone/Android/desktop WireGuard Gateway acceptance (MIN-24) | **BLOCKED**, separate from this Desktop skeleton |
| MIN-38 Done, any Desktop tag/Release/GA, MIN-26 default switch | **NOT DONE**; supervisor merged/pushed the hardening skeleton only |

## 8. Supervisor review follow-up (50fe86c -> follow-up commit)

1. **Stable self-attestation bypass removed:** deleted the mutable
   `vars.DESKTOP_STABLE_SIGNING_EVIDENCE` path and evidence JSON input;
   `stable-gate`, stable `package` and stable `verify` unconditionally fail
   closed. Negative tests cover hand-written all-true JSON and receipt-shaped
   JSON for another tag/commit/artifact through all three entry points.
2. **arm64 enforced:** workflow adds `aarch64-apple-darwin`, builds with
   explicit target and fixed arm64 binary path; package/verify require thin
   arm64 Mach-O; x86_64/script/malformed fixtures rejected.
3. **Licenses corrected:** no blanket Rune MIT; rune-svg is
   `MIT AND BSD-3-Clause`, rune-text-fonts `MIT AND OFL-1.1`, rune-a11y
   `UNKNOWN` with third-party notices; 47 audited Rune MIT names + root notices;
   unknown Rune packages become UNKNOWN; `--require-clear` fails while UNKNOWN
   packages exist. Inventory/SBOM/manifest/tests updated.
4. **Archive verification strengthened:** exact archive/manifest file-set
   equality; rejects extra unlisted files, symlink/hardlink/non-regular entries,
   duplicates, traversal/absolute paths; archive name and previewNumber must
   agree with tag-derived expectations.
5. **Counts derived, not hardcoded:** removed 74/23/22/73 constants from scripts
   and tests; inventory and package verifier derive counts/package/component sets
   from `desktop/Cargo.lock` and validate stale/mismatched inventories. D3 final
   lock was merged from `main@b498080` and evidence regenerated for it; future
   lock changes require re-evidencing.

D3 final lock was merged into the branch from `main@b498080` and inventory/
SBOM/evidence were regenerated (307 packages, 50 Rune git, 254 registry, 3
local packages, 306 SBOM components, 254 UNKNOWN license packages). Follow-up
validation: `PASS=20`; evidence/MANIFEST regenerated and verified; no amend of
`50fe86c`, no push/Linear/tag/Release change, no Preview/GA release.

The supervisor accepted and merged the hardening skeleton. It does not claim
release readiness, installation success, Apple trust, Windows runtime or
physical device acceptance; those gates keep MIN-38 In Progress.


## 8. D6-E — License/notice closure bring-up (accepted on main)

- **Branch / worktree / base:** `claude/pb2-d6e-license-closure` at
  `.agents/worktrees/claude-pb2-d6e-license-closure`, based on `main@37f28ea`
  and accepted into `main` at `738d15d` (the implementation work made no
  Linear/tag/Release change and no edits to `desktop/src/**`,
  `desktop/tests/**`, D4 traffic evidence, `minimal/` release flow or MIN-23
  accepted files).
- **Implemented:** deterministic Desktop inventory schema 2 using
  `cargo metadata --locked --offline` + local fetched registry `.crate` archives
  + pinned Rune checkout git objects; per-package SPDX normalization/validation
  (legacy `A/B` -> `A OR B`, raw retained), source/checksum/repository/direct/
  release-graph flags, LF-normalized sorted/hashed license/notice texts, and
  generated `THIRD_PARTY_LICENSES.md`, `THIRD_PARTY_NOTICES.md`, `LICENSE`,
  `licenses/` bundle. Rune obligations preserved (`rune-svg` MIT AND
  BSD-3-Clause; `rune-text-fonts` MIT AND OFL-1.1 with Inter/Plex; root
  notices; `rune-a11y` remains UNKNOWN). Preview workflow now fetches locked
  inputs and runs `desktop_release_inventory.py --require-clear` before build and
  package/publish, failing closed on any UNKNOWN. Packager/verifier require and
  hash-check the generated bundle; existing tag/arm64/Mach-O/archive/stable
  negative tests preserved.
- **Result:** 307 locked packages = 50 Rune git + 254 registry + 3 local;
  **299 traceable**, **8 UNKNOWN**; 199 unique normalized texts; 208 bundle
  files; `--require-clear` fails closed (8 UNKNOWN); contract test `PASS=23`.
  Full bundle/logs/MANIFEST in `docs/status/evidence/min38/d6e/`.
- **Remaining UNKNOWN (not silently cleared; no unpinned upstream text used):**
  1. `alloc-stdlib@0.2.4` (registry, BSD-3-Clause declared; crate ships no
     LICENSE/COPYING/NOTICE/UNLICENSE text).
  2. `alloc-stdlib@0.3.0` (registry, BSD-3-Clause declared; no shipped text).
  3. `asn1-rs-impl@0.2.0` (registry, declared `MIT/Apache-2.0`; no shipped text).
  4. `boringtun@0.7.1` (registry, BSD-3-Clause declared; no shipped text).
  5. `r-efi@7.2.0` (registry, MIT OR Apache-2.0 OR LGPL-2.1-or-later declared;
     no shipped text).
  6. `rsqlite-vfs@0.2.0` (registry, MIT declared; no shipped text).
  7. `valuable@0.1.1` (registry, MIT declared; no shipped text).
  8. `rune-a11y@0.0.1` (Rune git; AccessKit Apache-2.0 OR MIT, Chromium
     BSD-style, kurbo Apache-2.0 OR MIT notices not yet clearly mapped;
     `RUNE-A11Y-THIRD_PARTY_NOTICES.md` preserved).
- **Legal/review boundary:** engineering notice bundle only, not legal advice or
  legal clearance. `rune-a11y` must remain UNKNOWN until per-notice mapping
  review; the 7 registry crates remain UNKNOWN unless fixed-source/public texts
  are obtained with recorded origin/hash. MIN-38 remains In Progress, not Done;
  Preview/stable remain blocked while UNKNOWN > 0.

## 9. Consolidated status after D6-F and D6-H (current main)

- **D6-F — license provenance:** accepted and merged at `479e1b1` / `c25d4f7`.
  The seven registry crates listed above now have official upstream provenance
  pinned to the published `.crate` source commits, with stored raw texts,
  raw/LF SHA-256, explicit SPDX options and negative provenance tests. Current
  inventory: 307 locked packages, 306 traceable, **1 UNKNOWN**
  (`rune-a11y`); `--require-clear` remains fail closed.
- **D6-H — app icon:** accepted and merged at `812700a`. Project-owned ProxyBot
  SVG was recovered from repository history, converted to a validated multi-size
  ICNS, embedded in `ProxyBot.app/Contents/Resources`, referenced by Info.plist,
  hashed in manifest/archive and verified through real arm64 repackage/runtime
  evidence. Icon gap is closed.
- **Integrated verification:** merged main contract regression passes
  **PASS=25** with both provenance and icon negative suites. MIN-38 remains
  In Progress for the remaining `rune-a11y` notice/SPDX review, real signing/
  notarization/Gatekeeper, clean external Mac install/upgrade/uninstall,
  Windows and physical-device gates. No tag or Release was created.
