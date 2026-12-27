# MIN-38 D6-L — Open-source community unsigned Desktop Preview

- **Task:** MIN-38 D6-L (Linear recorded; assigned to DeepSeek Harness).
- **Branch / worktree:** `dsh/pb2-d6l-community-release` at
  `.agents/worktrees/dsh-pb2-d6l-community-release`.
- **Base:** `main@5e0fca8c87e5a2f3487f0c1e1f3a3d63440ba7ca`.
- **Ownership:** only `.github/scripts/desktop_release_inventory.py`, its
  contract test, `.github/workflows/desktop-preview-release.yml`, the new
  owner policy manifest/script, desktop README/release docs/checklist, and D6-L
  report/evidence are changed. `desktop/src/**`, `minimal/**`, D6-K stable
  signing scripts/workflow, package/icon scripts, D6-G/D6-H files and cmux
  Gateway docs are untouched.
- **Status:** **independently reviewed and merged into `main` at `8363b3c`.**
  This task created no tag or Release and made no signed/notarized claims;
  actual publication remains the separate release step.

## 0. Owner decision and two modes

The project owner decided that the current Desktop edition is an open-source
community edition that users may download, install and use as an **unsigned
Preview**. It is **not submitted to the App Store**. Real Apple Developer
ID/notarization/stapler/Gatekeeper/clean-external-Mac validation and Apple
credentials are not community-edition close prerequisites, but this work does
not claim Apple signing, notarization, Gatekeeper acceptance or Apple trust.

| Mode | License gate | Signing / publication | Status |
| --- | --- | --- | --- |
| **strict / commercial** | `desktop_release_inventory.py --require-clear` with **no** community policy; requires zero UNKNOWN and unchanged `clear_for_release=true` rules | D6-K stable signing dry-run / stable workflow unchanged and fail-closed; no community bypass | Fails closed while `rune-a11y` is UNKNOWN |
| **open-source-community Preview** | `--require-clear --community-release-policy .github/scripts/desktop_community_release_policy.json`; owner policy must match its pinned SHA and exact approved fields | Unsigned arm64 Preview prerelease; no Apple credentials/secrets; not notarized, no App Store, no stable/GA | Passes only with the verified notice-preserved policy and bundle |

The community mode is not a relaxation of strict `--require-clear`: without
the explicit owner policy, `--require-clear` still exits 1 with
`1 UNKNOWN license packages block stable and release`. Neither inventory nor
SBOM is rewritten to make `rune-a11y` traceable.

## 1. Owner-approved notice-preserved policy

Policy manifest: `.github/scripts/desktop_community_release_policy.json`
(schema 1, `policyVersion=1`, SHA-256
`d7bb701782bcc1eabf3d6221772cc6b6cb0c861bb7ff4f3d527e5d43f218ce72`,
hard-pinned in the generator). Its exact fields include:

- `mode=open-source-community`, `channel=preview`, `status=approved`,
  `strictRequireClearUnchanged=true`;
- `allowedUnknowns`: exactly `license:rune-a11y@0.0.1` (`name=rune-a11y`,
  `version=0.0.1`, `kind=rune`, `license=UNKNOWN`, `licenseStatus=unknown`);
- `pinned`: lockfile SHA-256
  `d564d837f67269c3441fa715d3c9be9b9555a9ff4951a5151ae86ac1541b3ead`,
  Rune rev `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`, desktop version `0.0.1`;
- `requiredTexts` (LF SHA-256): AccessKit `LICENSE-MIT`
  `23f18e03…`, `LICENSE-APACHE` `62c7a1e3…`, `LICENSE.chromium` `845022e0…`;
  kurbo `LICENSE-MIT` `23c23145…`, `LICENSE-APACHE` `cfc7749b…`;
- `requiredRawBundleFiles` (raw SHA-256): `LICENSE` `673a0ac1…`,
  `licenses/RUNE-LICENSE.txt` `b1fe69af…`,
  `licenses/RUNE-THIRD_PARTY_NOTICES.md` `69d456bf…`,
  `licenses/Inter-LICENSE.txt` `262481e8…`,
  `licenses/IBMPlexMono-LICENSE.txt` `7e6b2818…`,
  `licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md` `9d913071…`,
  `licenses/RUNE-SVG-LICENSE-BSD-3-CLAUSE.txt` `5fb1e4a5…`;
- `requiredReleaseFiles`: `LICENSE`, `THIRD_PARTY_INVENTORY.json`,
  `THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_NOTICES.md`,
  `THIRD_PARTY_LICENSES.md`;
- `releaseConstraints`: unsigned=true; signed/notarized/stapled/gatekeeper/
  appleTrustClaim/appStore/stableAllowed/appleCredentialsRequired=false;
- `ownerApproval`: authority `project-owner`, decision
  `open-source-community-edition`, approved=true, scope/record as recorded in
  the manifest. This is an owner-approval record in the reviewed repository,
  not a cryptographic signature or legal opinion.

Unknown handling is **notice-preserved**. `rune-a11y@0.0.1` remains
`license=UNKNOWN` / `licenseStatus=unknown`; inventory `clear_for_release`
remains `false`; the UNKNOWN remains in inventory and SBOM; no combined SPDX
expression or legal conclusion is invented. The community generator now
includes the verified AccessKit/kurbo/Chromium license texts in the `rune-a11y`
`licenseFiles` and generated `licenses/texts/<hash>.txt` bundle (8 texts total
for rune-a11y: Rune license/notice plus these 5 component texts, plus the
pinned Rune A11Y notice is at `licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md`).
Current generation: 307 packages = 306 traceable + 1 UNKNOWN, 204 unique
normalized texts, 213 bundle files; registry notices and all license texts
remain in `THIRD_PARTY_NOTICES.md` / `THIRD_PARTY_LICENSES.md` / `licenses/` /
SBOM.

## 2. Generator and policy script

- `desktop_release_inventory.py` keeps strict `require_clear_failures()` and the
  existing `--require-clear` default unchanged. New explicit
  `--community-release-policy PATH` requires `--require-clear`, validates the
  owner policy SHA/fields/current lock/Rune/desktop version, and runs
  `community_policy_failures(inventory, sbom, files, policy)` instead of the
  strict zero-UNKNOWN check. Missing/tampered/wrong-version/stale policy,
  malformed UNKNOWN state, missing/tampered required texts/notices/SBOM, or
  rewritten UNKNOWN state fail closed.
- `community_policy_failures` verifies: exactly the allowed `rune-a11y` UNKNOWN;
  every other package traceable with valid license/notice/license files; all
  required AccessKit/kurbo/Chromium text hashes present in rune-a11y
  `licenseFiles` and `licenses/texts/<hash>.txt`; required raw Rune/notice
  bundle files and hashes; full-text hash headings in `THIRD_PARTY_LICENSES.md`;
  rune-a11y attribution in `THIRD_PARTY_NOTICES.md`; every licenseFiles bundle
  path present/hash-matching; SBOM components match inventory packages, retain
  rune-a11y's UNKNOWN license state, and SBOM/inventory files are present.
  Generator `--verify-output` still validates every generated bundle file and
  the strict extra-file gate is unchanged.
- New `.github/scripts/desktop_community_release_policy.py`:
  - `validate-policy --policy PATH`: loads the hash-pinned policy and prints
    `COMMUNITY_POLICY_VALIDATE: PASS ... unsigned=true notarized=false
    appleTrustClaim=false appStore=false ...`;
  - `verify-artifact --artifact-dir DIR --policy PATH`: verifies the release
    manifest is `channel=preview`, `preview=true`,
    `signing.status=unsigned-preview-not-notarized`, `unsigned=true`,
    notarized/stapled/gatekeeper false, no signing evidence, no signed/
    appleTrust claim; verifies the archive checksum and that the archive and
    `ProxyBot.app/Contents/Resources/` contain all required top-level/license/
    notice/SBOM files with required hashes; parses archived inventory/SBOM,
    reruns `community_policy_failures`, checks manifest license/SBOM/inventory
    hashes and unsigned/not-stable `RELEASE-STATUS.txt` labels. It never signs,
    notarizes, contacts Apple or publishes.

## 3. Preview workflow and documentation

`.github/workflows/desktop-preview-release.yml` remains tag-only
`desktop-v*-preview.*`, arm64/Mach-O, bundle/icon/checksum/SBOM and unsigned
Preview only:

- supply-chain job validates the owner policy
  (`desktop_community_release_policy.py validate-policy`) and runs
  `desktop_release_inventory.py --require-clear --community-release-policy
  .github/scripts/desktop_community_release_policy.json` (still no Apple
  secrets);
- build-macos job runs the same strict gate + explicit community policy, keeps
  the fixed arm64 target/binary path, unsigned preflight and package/verify,
  and runs `verify-artifact` on the packaged Preview;
- publish-preview job re-verifies the package and community notice policy on
  `release-assets` before publishing a GitHub **prerelease**; title/body state
  **OPEN-SOURCE COMMUNITY PREVIEW — UNSIGNED, NOT DEVELOPER ID SIGNED, NOT
  NOTARIZED, NOT STAPLED**, not App Store, no Apple/Gatekeeper/Apple-trust claim,
  `rune-a11y` UNKNOWN notice preservation, checksum/install/source-build docs;
- workflow contains no `secrets.`, never publishes stable/GA, does not overwrite
  Lite assets, and leaves `desktop-stable-release.yml` / D6-K stable signing
  scripts unchanged and fail-closed.

User-facing updates: `desktop/README.md` and new
`docs/desktop-release-notes.md` give download, SHA-256 verification, extract/
install and Gatekeeper first-launch limitation, removal, build-from-source
alternative, notice policy and no-App-Store/no-Apple-trust wording;
`docs/desktop-release-contract.md` adds the D6-L two-mode/current contract and
updates the old strict-only Preview statements; `docs/release-checklist.md`
adds the open-source community Preview checklist.

## 4. Verification and evidence

Commands:

```sh
python3 .github/scripts/desktop_release_inventory.py --output-dir <fresh-tmp> \
  --require-clear                     # strict: expected exit 1 (1 UNKNOWN)
python3 .github/scripts/desktop_community_release_policy.py validate-policy \
  --policy .github/scripts/desktop_community_release_policy.json
python3 .github/scripts/desktop_release_inventory.py --output-dir <fresh-tmp> \
  --require-clear --community-release-policy \
  .github/scripts/desktop_community_release_policy.json --verify-output
PYTHONDONTWRITEBYTECODE=1 bash .github/scripts/test-desktop-release-contract.sh
```

Observed:

- Strict `--require-clear` (no policy): **exit 1** with `1 UNKNOWN license
  packages block stable and release` and `rune-a11y@0.0.1` not traceable/no
  valid license. No strict relaxation.
- Owner policy `validate-policy`: **PASS** (sha256 `d7bb7017…`, unsigned,
  notarized=false, appleTrustClaim=false, appStore=false).
- Community mode `--require-clear --community-release-policy … --verify-output`:
  **PASS** (`COMMUNITY_RELEASE_POLICY: PASS mode=open-source-community
  channel=preview ... allowed_unknown=license:rune-a11y@0.0.1
  strict_require_clear_default=preserved`); inventory 307 = 306 traceable +
  1 UNKNOWN (`rune-a11y`), `clear_for_release=false`; bundle includes all
  required texts/notices/SBOM.
- Contract test: **DESKTOP-RELEASE-CONTRACT RESULT: PASS=29**. Includes strict
  gate unchanged; community mode positive/negative; policy missing/tampered/
  wrong-version/field tamper rejected; required text/notice missing/hash
  tamper rejected; UNKNOWN rewrite/clear rejected; SBOM UNKNOWN rewrite
  rejected; community artifact verifier rejects unsigned-written-stable and
  signed/notarized claims; workflow YAML assertions for preview no-secrets,
  community policy flags/validation/artifact checks, unsigned prerelease body,
  and stable workflow strict/no-publish/no-community-policy preservation.
- Reproducibility: fresh-temp community generation with `--verify-output`
  (`reproducibility-check.txt`) rc=0; generated subset
  (`THIRD_PARTY_INVENTORY.json`, SBOM, notices, licenses, `LICENSE`,
  `licenses/`) byte-identical to `docs/status/evidence/min38/d6l/`.
- Evidence under `docs/status/evidence/min38/d6l/`: generated community
  inventory/SBOM/notices/licenses, `inventory-generation.txt`,
  `strict-require-clear-gate.txt`, `community-policy.json`,
  `contract-test.txt`, `remaining-unknown.txt`, `reproducibility-check.txt`,
  `environment.txt`, `base-commit.txt`, `scope.txt`, `test-summary.txt` and
  `MANIFEST.sha256` (verified by `shasum -a 256 -c`).

## 5. Blockers / not claimed

| Item | Status |
| --- | --- |
| Apple Developer ID signing, notarization, stapler, Gatekeeper acceptance, Apple trust | **Not claimed**; community Preview is explicitly unsigned. D6-K optional signed dry-run and stable workflow remain separate/fail-closed. |
| App Store distribution | **Not pursued / not claimed**; open-source community Download/GitHub Release distribution only. |
| Stable/GA release | **Not claimed / not published**; stable remains fail-closed. No tag or Release created by this task. |
| `rune-a11y@0.0.1` license clearance | Still **UNKNOWN**; community policy is notice-preserved and requires verified AccessKit/kurbo/Chromium texts, RUNE-A11Y notice, registry notices and SBOM. Not a license-clearance rewrite or legal conclusion. |
| Windows x64 | Compile-only boundary; no Windows Preview artifact or Windows signing claim. |
| Other product/device/Apple-external gates | Physical devices, root/Gateway, clean external Mac, signing/notarization and MIN-38 Done are not claimed. cmux Gateway docs and D6-J files were not touched. |

## 6. Supervisor verification and merge

- The supervisor independently verified that strict `--require-clear` without a
  community policy still exits 1 with the one `rune-a11y` UNKNOWN, while the
  explicit hash-pinned owner policy makes the notice-preserved community
  Preview generation pass. In community mode `rune-a11y` remains
  `license=UNKNOWN`; no SPDX or legal conclusion was rewritten.
- Independent checks on `d5c27b2`: policy validation **PASS**, community
  `--require-clear --community-release-policy ... --verify-output` **PASS**,
  contract suite **PASS=29**, and all **227** D6-L evidence-manifest entries
  verified OK. The resulting bundle has 307 packages, 306 traceable, 1
  disclosed UNKNOWN, 204 unique normalized texts and 213 bundle files.
- D6-L was merged into `main` at `8363b3c`. The parent MIN-38 evidence manifest
  records `./d6l/MANIFEST.sha256` with digest
  `c6abcaba8e3ff4e8f10971984eee26363ad7efe18c68acd2db87ebf4b8d6d1e9`.
  Actual unsigned community publication is a separate external release step;
  this merge alone does not claim a downloaded artifact already exists.

## 7. Actual community Preview publication

- Preview.2 was published first but browser-downloaded builds failed because
  its `.app` had only the executable linker signature and failed strict bundle
  verification. `8167bcd` fixes packaging with a credential-free ad-hoc bundle
  signature (`com.proxybot.desktop`, `_CodeSignature/CodeResources`); the
  current release is
  https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.1-preview.3 .
- The release was built from the real arm64 macOS binary, packaged with the
  community inventory (435 files), and passed both `desktop_release_package.py
  verify` and `desktop_community_release_policy.py verify-artifact`. Archive
  SHA-256: `103ca3c8cbc610651a18141be85711c61d4590d6433f8a304428126e1598f583`.
- Preview.3 is ad-hoc signed for integrity only, still not Developer ID signed,
  not notarized and not Apple-trusted. After checksum verification, users may
  clear quarantine from the installed app only and open it.
- Published assets include the archive/checksum, release manifest, unsigned
  status, LICENSE, inventory, SBOM, notices and full license-text summary. The
  release is explicitly unsigned/not-notarized/no-Apple-trust/no-App-Store;
  `rune-a11y` remains UNKNOWN with notices preserved. Windows remains
  compile-only and physical-device validation is not claimed.

## 7. CI follow-up — build-macos offline metadata fetch

- **Failure:** GitHub Actions workflow run `52113565145`
  (`.github/workflows/desktop-preview-release.yml`, Preview tag
  `desktop-v0.0.1-preview.1`) failed in the **Build macOS arm64 unsigned
  Preview** job at the inventory gate with
  `cargo metadata failed: failed to download bumpalo v3.20.4 ... --offline was
  specified`.
- **Root cause:** `build-macos` only built the
  `aarch64-apple-darwin` target before the inventory gate. That target build
  did not download every crate required by host/all-target `cargo metadata`
  for the offline inventory pass. The separate `supply-chain` job passed
  because it already ran `cargo fetch --locked` before its inventory step.
- **Fix:** added one secret-free step to `build-macos`:
  `cargo fetch --locked --manifest-path desktop/Cargo.toml`. It runs after
  `Setup Rust` + `Add macOS arm64 Rust target` and after the `Cache cargo`
  restore of `~/.cargo/registry`, `~/.cargo/git` and `desktop/target`, and
  before the MIN-47 pin check, the `aarch64-apple-darwin` release build and
  the inventory/license gate. Without `--target`, `cargo fetch` downloads the
  dependencies for all targets, so the offline `cargo metadata` gate has the
  complete host/all-target set. It is the same locked manifest and command the
  passing `supply-chain` job uses, references no repository secrets, and the
  existing `actions/cache` key on `desktop/Cargo.lock` saves/reuses the
  populated registry and git cache for the build and later runs.
- **Contract assertion:** `test-desktop-release-contract.sh` now requires the
  `Add macOS arm64 Rust target` step, exactly one fetch step containing that
  command, fetch after target setup and cache restore and before the build and
  `--require-clear --community-release-policy` inventory steps, plus no
  `secrets.` in the fetch step. Full suite result:
  **`DESKTOP-RELEASE-CONTRACT RESULT: PASS=30`**.
- **Scope:** only `.github/workflows/desktop-preview-release.yml`,
  `.github/scripts/test-desktop-release-contract.sh`, this report and the
  separate `docs/status/evidence/min38/d6l-ci-fetch-fix/` evidence directory
  changed on branch `dsh/pb2-d6l-ci-fetch-fix` based on `main@97a14c9`. No
  stable workflow, D6-K signing script, package/icon script, `desktop/src/**`
  or `minimal/**` change; no existing tag was moved; nothing was pushed and no
  `main`/Linear/tag/Release was modified.
