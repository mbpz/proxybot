# MIN-38 (PB2-D6) — Desktop Preview release CI/contract skeleton

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-d6-desktop-release` at
  `.agents/worktrees/dsh-pb2-d6-desktop-release`
- **Base:** `main@02c2875a24a000de7d73465bea57f13af7d1c04a`
- **Status:** **D6-A/B/C engineering skeleton + D6-D fake-tool regression
  complete; NOT A RELEASE.** Leaves D3-D5, real Desktop Preview/install,
  Apple signing/notarization/Gatekeeper, Windows runtime and physical-device
  gates open. Stops for supervisor review; MIN-38 is **not Done**.
- **Isolation:** only new Desktop-specific scripts/workflows/contract/tests/
  evidence and this report were added. Existing `desktop/` files, the
  `minimal/` release flow (including `minimal-v2.1.1`) and MIN-23 scripts were
  not modified. No main, push, Linear, tag, Release or MIN-26 GA/default switch
  change was made.

## 1. Deliverables

| D6 | Deliverable |
| --- | --- |
| A | `.github/scripts/validate-desktop-release-tag.sh`; channel/tag/generation mapping in `docs/desktop-release-contract.md` §1 |
| B | `.github/scripts/desktop_release_inventory.py`; `.github/scripts/desktop_release_package.py`; `.github/scripts/desktop-signing-preflight.sh`; `.github/workflows/desktop-preview-release.yml`; `.github/workflows/desktop-release-contract.yml`; contract §2–3 |
| C | `.github/workflows/desktop-stable-release.yml`; fail-closed signing/evidence gate in the packager and preflight; contract §4 |
| D | `.github/scripts/test-desktop-release-contract.sh`; deterministic fake Preview evidence under `docs/status/evidence/min38/` |
| Review | this report, `docs/status/evidence/min38/blockers.txt`, `docs/status/evidence/min38/MANIFEST.sha256` |

No existing file was edited. The single independent delivery commit adds the
files above; its SHA is reported in the handoff message (base is the immutable
commit shown above).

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
   Rust, pin check, `cargo build --release --locked --manifest-path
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
notarization or Gatekeeper step. Its build target is the current spike binary
`desktop/target/release/proxybot-desktop-spike`; the packaged app uses the
canonical Desktop identity below. When D3-D5 renames the package/binary, that
path and the workflow must change together (recorded as an open transition in
the contract).

### Pinned Rune / license inputs reused

Read-only current inputs: Rune git `https://github.com/anomalyco/rune` at
`fe9b5cfd5409a32d66958d3ecad4645197ae2c75`, 39 active crates, 11 features,
7594 verified blobs, six recorded license/notice texts, `Cargo.lock` SHA-256
`65344b6c2c4d982830571088303ea8c02197fcf5529db9fcaba45911fc7b4466`
(74 packages: 50 Rune git, 23 registry, 1 workspace; no `sing-box`, no
`psychoscript`, no path). `minimal/Cargo.toml` has no Rune dependency.

`desktop_release_inventory.py` verifies these read-only inputs and emits
deterministic:

- `THIRD_PARTY_INVENTORY.json` — schema 1, 74 packages, 50 Rune git, 23
  registry, 1 workspace, six recorded license files, **22 UNKNOWN transitive
  crates.io licenses**.
- `THIRD_PARTY_SBOM.cdx.json` — CycloneDX 1.5, 73 components (root excluded),
  Rune/tokio marked MIT, other registry licenses explicitly UNKNOWN, no
  `sing-box`.
- Six recorded license hashes: `RUNE-LICENSE.txt`,
  `RUNE-THIRD_PARTY_NOTICES.md`, `Inter-LICENSE.txt`,
  `IBMPlexMono-LICENSE.txt`, `RUNE-A11Y-THIRD_PARTY_NOTICES.md`,
  `RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt`.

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
  `THIRD_PARTY_NOTICES.md`, all six license files, deterministic
  inventory/SBOM, and `RELEASE-STATUS.txt`;
- `proxybot-desktop-<version>-preview-macos-arm64.tar.gz` (current synthetic
  name `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`), its `.sha256`
  sidecar and `release-manifest.json` (release/source/bundle/signing/platforms/
  licenses/archive/files; all file bytes+SHA-256; Windows compile-only entry;
  preview number in the tag/manifest).

Archives use sorted paths, mtime=0, uid/gid=0, empty user/group and gzip
mtime=0. Two identical fake inputs produced byte-identical archive, sidecar and
manifest in the regression. Output under `minimal/`, `desktop/artifacts/` or
`crates/` and non-empty output directories are refused. Verification rejects
forbidden Lite/profile/CA/capture entries; no historical artifact is copied.

### Windows x64 boundary

Windows x64 is **compile-only** in this skeleton. No Windows Preview artifact,
runtime/window, installer or signing is produced. The manifest records
`artifact=null`, `status=compile-boundary-only-not-a-preview-artifact`,
`signing=unsigned-not-configured`; Rune's real Windows `bundle` capability is
**UNKNOWN**. MIN-47's Windows result was also compile-only.

## 4. D6-C — Unsigned Preview and fail-closed stable gate

- Preview manifest status is `unsigned-preview-not-notarized` with
  `unsigned=true`, `notarized=false`, `stapled=false`, `gatekeeper=false` and
  no signing evidence. `RELEASE-STATUS.txt` says `UNSIGNED PREVIEW`; workflow
  Release title/body explicitly say **UNSIGNED, NOT NOTARIZED**. No Preview
  path reads Apple secrets or calls codesign/notarytool/stapler/spctl.
- `desktop-stable-release.yml` is deliberately a fail-closed gate only: stable
  tag validation, step-scoped presence check of six required secret names plus
  optional signing identity and required macOS tool names, then a required
  evidence JSON. It has no build, signing, notarization, upload or publish
  action, no `contents: write` and no `action-gh-release`.
- Secrets are mapped **only** on the preflight step:
  `DESKTOP_MACOS_DEVELOPER_ID_P12_BASE64`,
  `DESKTOP_MACOS_DEVELOPER_ID_P12_PASSWORD`,
  `DESKTOP_MACOS_KEYCHAIN_PASSWORD`, optional
  `DESKTOP_MACOS_SIGNING_IDENTITY`, `DESKTOP_APPLE_NOTARY_KEY_ID`,
  `DESKTOP_APPLE_NOTARY_ISSUER_ID`, `DESKTOP_APPLE_NOTARY_KEY_P8_BASE64`.
  The preflight checks presence only, prints no values, reads no unrelated
  local secrets and never contacts Apple.
- Stable evidence must declare schemaVersion 1, channel stable, bundle
  `com.proxybot.desktop`, matching version, `developerId=true`,
  `hardenedRuntime=true`, `codesignVerified=true`,
  `notarizationStatus=Accepted`, `staplerValidated=true` and
  `gatekeeperAccepted=true`. `stable-gate` only validates this field shape and
  tag/version/commit matching; **it is not a real receipt verifier and performs
  no signing**. No receipt/evidence was fabricated or set; real Apple
  credentials, notarization, stapler, Gatekeeper and clean external Mac checks
  remain **BLOCKED/UNKNOWN**.

## 5. D6-D — Fake-tool regression results

Command:

```sh
bash .github/scripts/test-desktop-release-contract.sh
```

Result: **PASS=17** (`docs/status/evidence/min38/contract-test.txt`). It uses
temporary git repos, synthetic tag/commit/binary, and fake tools/environment
only. It performs no real network signing/publishing and reads no real secrets.
Coverage:

- shell `bash -n` and Python `compile` for all new scripts;
- annotated Preview/stable tag acceptance; commit mismatch, wrong/missing
  version, malformed formats, Lite `minimal-v*` reuse and lightweight tags
  rejected; Cargo.toml/lock version mismatch rejected;
- existing `check_rune_pin.py --no-source`, deterministic inventory/SBOM and
  74/50/23/6/22 assertions; 73 SBOM components; no sing-box;
- Preview bundle/archive/checksums/source manifest/license/SBOM assertions;
  byte-identical rebuild output for identical inputs;
- packaging refuses output under `minimal/`; unsigned Preview cannot verify as
  stable; missing stable evidence fails closed;
- tampered manifest source commit and, after archive rehash, tampered
  checksum, missing license/SBOM, forbidden Lite asset, wrong bundle id
  `com.proxybot.wrong`, and wrong bundle version are all rejected with the
  intended diagnostic;
- signing preflight: preview unsigned, stable BLOCKED with missing
  names/tools, READY with fake names+tools, and no secret output;
- PyYAML semantic assertions: Preview tag trigger/no secrets/unsigned
  prerelease; stable no publish or `contents: write`, secrets only in the
  approved step-level preflight env; contract workflow no secrets.

## 6. Evidence and commands

Evidence directory: `docs/status/evidence/min38/` with `MANIFEST.sha256`.

Key files:

- `contract-test.txt` — full PASS=17 regression output.
- `pin-check-nosource.txt` / `pin-check-local-checkout.txt` — MIN-47 pin
  checker with no source and with the pinned local checkout (7594 blobs).
- `inventory-generation.txt`, `THIRD_PARTY_INVENTORY.json`,
  `THIRD_PARTY_SBOM.cdx.json` — deterministic generated inventory/SBOM.
- `fake-preview/release-manifest.json`, `archive-contents.txt`,
  `archive-sha256.txt`, `package.txt`, `verify.txt`, `RELEASE-STATUS.txt`,
  `fake-binary.txt` — synthetic fake-binary Preview package evidence. The
  embedded archive hash is also recorded in `archive-sha256.txt`; the fake
  archive binary itself is not committed.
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
| D3-D5 productization; real `rune bundle` / real Preview build, launch, install, upgrade, uninstall on clean environment | **BLOCKED / NOT IMPLEMENTED** |
| Full MIN-47 clean git-source fetch/build gate re-run in D6 | **NOT EXECUTED**; existing MIN-47 PASS is a separate prerequisite and workflow uses the fast pin check |
| Real Apple Developer ID credentials, codesign, notarization, stapler, Gatekeeper and clean external Mac evidence | **BLOCKED / UNKNOWN**; no forgery |
| Windows x64 Preview artifact, real runtime/window and Windows signing | **UNKNOWN / BLOCKED**; compile-only boundary recorded separately |
| 22 transitive registry license entries | **UNKNOWN**; not legal clearance |
| Physical iPhone/Android/desktop WireGuard Gateway acceptance (MIN-24) | **BLOCKED**, separate from this Desktop skeleton |
| MIN-38 Done, any Desktop tag/Release/GA, MIN-26 default switch, main/push/Linear changes | **NOT DONE / NOT PERFORMED** |

The skeleton stops here for supervisor review. It does not claim release
readiness, installation success, Apple trust, Windows runtime or physical
device acceptance.
