# MIN-38 D6-H — ProxyBot app icon and bundle integrity

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d6h-app-icon` at
  `.agents/worktrees/claude-pb2-d6h-app-icon`
- **Base:** `main@e12a0b25d2df51ba3994848cc09f8d5a7137d5c8` (D6-G accepted).
- **Status:** **D6-H icon closure implemented, independently verified and merged
  into `main` at `812700a`. NOT A RELEASE / MIN-38 NOT DONE.** No Developer ID signing,
  hardened runtime, notarization, stapling, Gatekeeper, clean external Mac
  install or release publication is claimed. The inventory snapshot captured
  for D6-H still listed 8 UNKNOWN packages; D6-F was merged after D6-H and
  reduced the current main inventory to 1 UNKNOWN (`rune-a11y`), which still
  blocks `--require-clear`/publication.
- **Isolation:** did not modify `desktop_release_inventory.py`, D6-F
  provenance/license evidence, `desktop/src/**`, `desktop/tests/**`, `minimal/`
  or D4/D5 evidence/scripts; the implementation work made no
  main/push/Linear/tag/Release change; the supervisor merged the reviewed
  icon change. Owned
  changes are `desktop/assets/**`, `.github/scripts/desktop_release_package.py`,
  D6-G gate icon assertions, minimal icon sync in
  `.github/scripts/test-desktop-release-contract.sh`, and D6-H
  script/docs/evidence. D6-G gate/evidence were regenerated as requested so the
  icon gap is gone. The historical D6-G report snapshot is left unchanged; this
  report and the regenerated `docs/status/evidence/min38/d6g/` evidence describe
  the icon-complete state.

## 1. H1 — Project-owned icon provenance

- **Recovered project-owned source:** `desktop/assets/ProxyBot.svg`
  - SHA-256 `c4e4163ff27bd2a9f9b624e1a9b1897d09a51eee1ab6c47968948665890e2fa0`
    (1,485 bytes), recovered byte-for-byte from ProxyBot git history commit
    `819ec87518261b79835a2f607935d5268203f72e`
    (`feat: add app icon SVG with cyber neon style`, path `icons/icon.svg`).
  - Project-owned ProxyBot artwork for the packet-flow / cyber-neon design in
    `docs/history/superpowers/specs/2026-05-14-proxybot-update-icon-design.md`;
    licensed under the repository `LICENSE` (MIT, Copyright (c) 2024-2026
    ProxyBot Contributors). It contains only inline SVG shapes/colors/filter;
    no third-party logos, fonts or raster assets.
- **Legacy `src-tauri/icons/icon.icns` investigated and rejected:** commit
  `692c6c2f5404f1e16200ecf38f8f589d3238de30` (98,451 bytes) is the yellow/cyan
  Tauri starter-template logo (visual inspection), has only one `ic09` 512px
  chunk, and does not meet the required 16/32/128/256/512 + @2x size set. It is
  third-party template branding, not ProxyBot-owned; it is not copied, used or
  modified. This provenance and rejection are recorded in
  `desktop/assets/README.md` and `docs/status/evidence/min38/d6h/icon-provenance.md`.

## 2. H2 — Real ICNS validation and regeneration

- **Generated icon:** `desktop/assets/ProxyBot.icns`
  - **SHA-256:** `5ef92a678ba2a2ced2c6764d29efceb07d73dbc8f900fcd07cf4125d7bad16f2`
  - **Size:** 133,914 bytes; magic `icns`; declared length 133,914 equals actual
    length; 11 well-formed chunks: `ic04`, `ic05`, `ic07`, `ic08`, `ic09`,
    `ic10`, `ic11`, `ic12`, `ic13`, `ic14`, `info` (Retina chunks
    `ic10`–`ic14` present).
  - `file` reports `Mac OS X icon, 133914 bytes`; `iconutil -c iconset` extracts
    non-empty PNGs; `sips` verifies pixel dimensions for all required members:
    `16x16`, `16x16@2x` (32), `32x32`, `32x32@2x` (64), `128x128`,
    `128x128@2x` (256), `256x256`, `256x256@2x` (512), `512x512`,
    `512x512@2x` (1024). It additionally includes legacy 16/32 raw chunks
    `ic04`/`ic05` from `iconutil`.
  - Regenerated from the checked-in SVG with native macOS `sips` + `iconutil`
    through a temporary iconset; repeated regeneration produced the identical
    SHA-256. No `.iconset` directory or absolute path is committed.
- **Repeatable script:** `desktop/scripts/d6h-app-icon.py`
  - `--regenerate` verifies the audited SVG blob/hash, rasterizes to 1024px,
    builds the 10-member iconset in a temp directory, invokes `iconutil`, then
    validates.
  - `--check` is read-only and validates source provenance, ICNS magic/length,
    chunks, representative sizes, `file`, `iconutil -c iconset` extraction in a
    temporary directory and `sips` dimensions. Negative/refuse checks cover
    wrong magic/truncated/empty/missing sizes.
  - Evidence: `icon-validation.json`, `icon-check.txt`; source provenance:
    `icon-provenance.md`.

## 3. H3 — Packager, Info.plist, manifest and deterministic archive

- `.github/scripts/desktop_release_package.py` now:
  - requires `desktop/assets/ProxyBot.icns` (no fallback to a missing/bad icon)
    and validates real ICNS magic/declared length/chunks/representative sizes;
  - copies it to `ProxyBot.app/Contents/Resources/ProxyBot.icns`;
  - sets `CFBundleIconFile=ProxyBot.icns` and `CFBundleIconName=ProxyBot` in
    Info.plist (loose ICNS is shipped; there is no compiled asset catalog);
  - includes `ProxyBot.app/Contents/Resources/ProxyBot.icns` in `REQUIRED_APP`;
  - records icon SHA-256/bytes/format/chunk count/Info.plist values in the
    manifest `icon` object and includes the icon in archive `files` records
    (425 files total in the D6-H package, up from 424);
  - verification requires correct Info.plist icon fields, a present and valid
    ICNS, icon metadata and file-record hashes/bytes matching the extracted
    file; icons or extra resources not tracked by the manifest are rejected.
- The archive remains deterministic (sorted entries, mtime 0, uid/gid 0, gzip
  mtime 0); identical inputs still produce byte-identical archive/sidecar/
  manifest in the contract test.

## 4. H4 — Negative coverage and preserved safety gates

- **Package source negatives** (new): missing icon, wrong magic, truncated and
  empty source files fail packaging through the same `load_icon_source` path.
- **Verify archive negatives** (new): missing bundled icon, wrong ICNS magic,
  truncated ICNS, empty ICNS, wrong `CFBundleIconFile`, wrong
  `CFBundleIconName`, icon resource not tracked in manifest, and missing icon
  metadata all fail closed with explicit diagnostics.
- **Existing safety tests preserved:** Lite/minimal overwrite and archive
  contamination guards, arm64 Mach-O validation (x86_64/script/malformed
  rejection), unsigned Preview/stable fail-closed, signing preflight,
  workflow no-secrets/arm64 assertions, and license/SBOM/notice bundle
  tamper/missing tests all remain passing.
- **Contract suite:** `DESKTOP-RELEASE-CONTRACT RESULT: PASS=24` (previously
  23; one new package-icon negative PASS group plus expanded archive negative
  coverage). Full log: `docs/status/evidence/min38/d6h/contract-test.txt`;
  focused negative log: `negative-icon-tests.txt`.

## 5. H5 — Real arm64 release re-package/verify and D6-G evidence refresh

- **Real build:** fresh temporary `CARGO_TARGET_DIR`
  (`cargo build --release --locked --target aarch64-apple-darwin --manifest-path
  desktop/Cargo.toml`), native macOS 27.3.1 arm64, Homebrew Rust/Cargo 1.100.1,
  2m07s, exit 0. Binary in temp target:
  - **SHA-256:** `468c3ad8e8f1ebe99303824b34e51b982248e187d669ad0cf9809142193c6623`
  - **Size:** 58,414,800 bytes; Mach-O thin 64-bit arm64 executable.
  - Source recorded in package metadata: `main@e12a0b25d2df51ba3994848cc09f8d5a7137d5c8`
    (D6-H changes add only icon assets/packager/tests/docs/scripts).
- **Inventory local-only:** current generator run without `--require-clear`;
  307 packages = 50 Rune git + 254 registry + 3 local; 299 traceable + **8
  UNKNOWN preserved** (7 registry no-text + `rune-a11y`); no `--require-clear`
  and no publication. Unknown gate remains blocked.
- **Packager/package+verify:** PASS to temp directory; archive
  `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`, 24,365,460 bytes,
  SHA-256 `9ad5bd50868f15983eaf57640daf181c0dc970915fa360c6117a6cd4ce9abb51`;
  manifest has 425 file records; `DESKTOP_PREVIEW_VERIFY: PASS`.
- **D6-G gate/evidence refreshed:** `desktop/scripts/d6g-arm64-preview-gate.py`
  now asserts the icon is present and matches the committed source; re-ran it
  against the real arm64 bundle in a temp extracted location. Result
  `D6G_ARM64_PREVIEW_VERIFY: PASS`; regenerated
  `docs/status/evidence/min38/d6g/` has:
  - `bundle-validation.json` `infoPlist.iconResources.present=true`,
    `CFBundleIconFile=ProxyBot.icns`, `CFBundleIconName=ProxyBot`,
    `resourceSha256=5ef92a67...`, `sourceSha256=5ef92a67...`, `gap=null`;
  - manifest icon hash/bytes match the bundled/extracted icon and source asset;
  - archive/package manifest file count 425, bundle text files 208, all file
    hashes verified;
  - blockers no longer list an icon GAP; real bundle launch and D3/D4/D5
    headless pages still PASS; lease/ports reacquire still PASS.
- **Bundle/archive icon consistency:** `bundle-icon-consistency.json` records
  source icon, manifest icon metadata/file record, extracted bundle icon,
  archive contents entry and all `iconSha256ConsistentAcrossSourceManifestBundleArchive=true`;
  `iconGapClosed=true`, `bundleIconGapAbsent=true`.
- **Evidence-only scope:** no icon bytes are committed except the SVG source and
  generated ICNS; no archive/binary/temp profile is committed; no host absolute
  paths in evidence.

## 6. Blockers and non-claims

- **BLOCKED/not claimed:** Developer ID signing/hardened runtime/notarization/
  stapling/Gatekeeper (linker ad-hoc signature may exist; D6-G evidence records
  it informationally); clean external Mac install/launch/upgrade/uninstall;
  LaunchServices/Finder/Spotlight; Windows runtime/Preview/signing; physical
  device WireGuard onboarding; real privileged Gateway start/stop; release
  tag/Release/GA/publication.
- **UNRESOLVED license gate:** the D6-H snapshot contained 8 UNKNOWN packages;
  after D6-F merged, current main has 1 UNKNOWN (`rune-a11y`). Local
  package/verify was permitted without `--require-clear`, while preview/stable
  publication remains fail-closed. No legal advice or legal clearance.
- **D6-H icon gap:** closed; no icon-resource gap remains in the current bundle,
  manifest, D6-G gate or regenerated D6-G evidence.

## 7. Evidence and reproduction

```sh
python3 desktop/scripts/d6h-app-icon.py --check
python3 desktop/scripts/d6h-app-icon.py --regenerate
bash .github/scripts/test-desktop-release-contract.sh
python3 desktop/scripts/d6g-arm64-preview-gate.py \
  --binary <temp-target>/aarch64-apple-darwin/release/proxybot-desktop-spike \
  --commit e12a0b25d2df51ba3994848cc09f8d5a7137d5c8 \
  --output-dir docs/status/evidence/min38/d6g
```

- D6-H evidence: `docs/status/evidence/min38/d6h/` (with `MANIFEST.sha256`).
- D6-G evidence refreshed: `docs/status/evidence/min38/d6g/` (with
  `MANIFEST.sha256`); parent `docs/status/evidence/min38/MANIFEST.sha256`
  updated and verified.
- Final commit SHA is reported in the handoff; worktree is clean after commit.
