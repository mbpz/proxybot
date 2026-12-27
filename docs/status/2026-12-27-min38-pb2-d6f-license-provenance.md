# MIN-38 D6-F — License text provenance for the remaining Desktop UNKNOWNs

- **Task:** MIN-38 D6-F (Linear recorded; assigned to DeepSeek Harness).
- **Branch / worktree:** `dsh/pb2-d6f-license-provenance` at
  `.agents/worktrees/dsh-pb2-d6f-license-provenance`.
- **Base:** `main@2872914a854c8ff8912dbfb5f30b5d39d3f53d57`.
- **Merge:** independently verified and merged into `main` by
  `c25d4f7a222ba32529d89e94189aa0741585541d` (including the already-merged
  D6-G/D6-H changes).
- **Scope / ownership:** only this branch, the inventory generator, its
  contract test, the pinned provenance manifest/texts added beside the
  generator, and D6-F docs/evidence are changed. `desktop/src/**`,
  `desktop/tests/**`, D5/D4 files, `minimal/**` and cmux's arm64 Preview
  validation files are untouched by this work. The implementation made no
  Linear, tag or Release change; the supervisor merged the reviewed change.
- **Status:** **engineering work complete, independently verified and merged.**
  MIN-38 remains In Progress; this is not a release, not a legal opinion and
  not legal clearance. The license gate intentionally remains fail-closed
  because `rune-a11y` is still UNKNOWN.

## 0. Result

The 7 registry packages that were UNKNOWN in D6-E because their published
`.crate` shipped no `LICENSE`/`COPYING`/`NOTICE` file now have pinned,
hash-verified license-text provenance:

- `alloc-stdlib@0.2.4`
- `alloc-stdlib@0.3.0`
- `asn1-rs-impl@0.2.0`
- `boringtun@0.7.1`
- `r-efi@7.2.0`
- `rsqlite-vfs@0.2.0`
- `valuable@0.1.1`

`rune-a11y@0.0.1` is reviewed and remains **UNKNOWN** (section 3). Final
inventory: **307 locked packages: 306 traceable, 1 UNKNOWN** (0 registry
UNKNOWN, 1 Rune UNKNOWN, 0 workspace UNKNOWN). `clear_for_release=false` and
`--require-clear` still fails closed with the remaining `rune-a11y` UNKNOWN and
the gate's `clear_for_release`/package-not-traceable diagnostics. Per the task,
the tooling, evidence and remaining-UNKNOWN list are committed; the gate is not
forced open.

The provenance records, raw upstream bytes and hashes are in
`.github/scripts/desktop_license_provenance.json` and
`.github/scripts/desktop_license_provenance/texts/`; generated artifacts and
logs are in `docs/status/evidence/min38/d6f/` (manifest hash in
`MANIFEST.sha256`). This is engineering provenance evidence, not legal advice.

## 1. How the provenance was established and verified

1. For each of the 7 locked registry packages, read the published
   `.crate` archive in the local Cargo cache. Its Cargo.lock checksum is the
   published package identity, and its `.cargo_vcs_info.json` records the exact
   upstream commit and `path_in_vcs` from which Cargo published that version.
   These are recorded in the manifest and re-read by the generator.
2. Verify in the official upstream repository at that exact commit that the
   package's `Cargo.toml` has the same package name/version/license/repository
   (the audited commits are listed below; all match). Use the repository-root
   license/notice file that applies to that package path. Fetch the official
   raw file bytes and store them verbatim under
   `.github/scripts/desktop_license_provenance/texts/` (a `.gitattributes`
   prevents checkout normalization).
3. Record for every file: package/version, official repository, immutable commit
   (and tag/tag-commit where available), exact `.crate` checksum and vcs
   commit/path, raw GitHub URL, **raw SHA-256**, **LF-normalized SHA-256**
   (UTF-8 decode, CRLF/CR -> LF, per-line trailing whitespace trimmed, trailing
   LF), raw/LF byte lengths, explicit SPDX expression and top-level options,
   and the file/package scope. The manifest's schema is 1.
4. The generator (`desktop_release_inventory.py`) loads the repository-pinned
   manifest and verifies all of the above **without network access**: manifest
   schema/legal-advice flag, duplicate keys, exact package version pairing,
   Cargo.lock source and checksum, the published `.crate` archive SHA-256 and
   `.cargo_vcs_info.json`, Cargo metadata repository and declared license,
   normalized SPDX expression and explicit `OR` options, official raw GitHub URL
   derived from repository + commit + file path, stored text raw/LF hashes and
   byte lengths, scope, and storedText path.
5. Fail-closed behavior: a missing manifest/entry, wrong version/checksum,
   wrong repository or URL, mismatch with Cargo metadata, missing/tampered text,
   bad SPDX/options, or a stale manifest entry (entry version not present in
   `Cargo.lock`) leaves the affected package UNKNOWN (and/or records a
   provenance issue), is reported in inventory/notices/evidence, and blocks
   `--require-clear`. It is never silently cleared. The manifest texts are
   included in the generated license/notice bundle with raw and LF hashes.

## 2. Pinned provenance records (7 cleared registry packages)

`URL` below is `https://raw.githubusercontent.com/<repo>/<commit>/<path>`; the
full URL, scope and both hashes for each file are also emitted in
`docs/status/evidence/min38/d6f/provenance-sources.txt` and in the inventory's
per-package `licenseProvenance` object. Raw and LF-normalized hashes are equal
for these files (they are already LF and have no trailing-whitespace
differences).

| Package@version | Official repo | Exact upstream commit / tag | `.crate` source / checksum | License text path (raw = LF SHA-256) | SPDX option(s) / scope |
| --- | --- | --- | --- | --- | --- |
| `alloc-stdlib@0.2.4` | `github.com/dropbox/rust-alloc-no-stdlib` | `ae42d22078b98549e987d2f03d12df7b984fde47` / tag `0.2.4` | crates.io index; `0e76a019e91224d279006ff972f1e984179a6e9feb050adba6ce8274aef23195`; vcs path `alloc-stdlib` | `LICENSE` `c0c56f26d9c051cac4d200c34c84e7ae9aaa853e01a982a1df08b09931e518ae` | `BSD-3-Clause`; repository-root LICENSE applies to the package/workspace member |
| `alloc-stdlib@0.3.0` | `github.com/dropbox/rust-alloc-no-stdlib` | `0a81fd6928ea3b33c8cd484aa4575d50ffb98012` / tag `0.3.0` | crates.io index; `0b5c1865780388bfa186411ab5f247819487fc4864c6e9c3106611fa347586e1`; vcs path `alloc-stdlib` | `LICENSE` `c0c56f26d9c051cac4d200c34c84e7ae9aaa853e01a982a1df08b09931e518ae` | `BSD-3-Clause`; repository-root LICENSE applies to the package/workspace member |
| `asn1-rs-impl@0.2.0` | `github.com/rusticata/asn1-rs` | `a20e5f7319c896737ad0f2557037817b91ad854f` / tag `asn1-rs-0.6.0` | crates.io index; `7b18050c2cd6fe86c3a76584ef5e0baf286d038cda203eb6223df2cc413565f7`; vcs path `impl` | `LICENSE-MIT` `a5c61b93b6ee1d104af9920cf020ff3c7efe818e31fe562c72261847a728f513`; `LICENSE-APACHE` `a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2` | declared `MIT/Apache-2.0` -> **`MIT OR Apache-2.0`**; options `MIT`, `Apache-2.0`; repository-root files at the exact commit (the package dir has no own copies there) |
| `boringtun@0.7.1` | `github.com/cloudflare/boringtun` | exact published commit `051c9d47dc9c5cb36e461b7d36dcd673820dc98b`; tag `boringtun-0.7.1` resolves to later prepare-0.7.1 commit `253f7afb2b3df9e952065d10bf2af19913cb176b`; LICENSE hash identical at both | crates.io index; `15dd6a8a89cbe8997f37ca0cf035e6ea4d64cd2ecea4aed83ffb9f99f7126939`; vcs path `boringtun` | `LICENSE.md` `6dbef24708bad8c727bd80cca58ba8aa1637cdcb2cc6e9a31ea49235717e9391` | `BSD-3-Clause`; repository-root LICENSE.md applies to the package |
| `r-efi@7.2.0` | `github.com/r-efi/r-efi` | `c0371abfefa6e779867c378f62f750747e320ca9` / tag `v7.2.0` | crates.io index; `985ede7b27e96936c369ba18787c9178af0ef38d130792fc88e936242a7071c4`; vcs path `""` (root) | `AUTHORS` `cfb1806058da831762bbfd08d2f44da0f4cba49339e0782d8985ed84d42de75e` (identical in `.crate` and upstream commit) | **`MIT OR Apache-2.0 OR LGPL-2.1-or-later`**; options `MIT`, `Apache-2.0`, `LGPL-2.1-or-later`; official AUTHORS license-notice file covers the package (MIT text verbatim; Apache/LGPL notices; no standalone LICENSE at this commit) |
| `rsqlite-vfs@0.2.0` | `github.com/Spxg/sqlite-wasm-rs` | exact published commit `3d8318430bacd7d6a1aafdf5b5e54fb0fee8d451` (no tag equals this commit; contained in tags 0.6.0..0.7.1); vcs path `crates/rsqlite-vfs` | crates.io index; `353b74f9810d5b085b6c42c9d86a5f0fdb795553235cdd48753b32e3809d18a7` | `LICENSE` `e1c1975c3474cce31722836f101a40ffaf1cc784e4d2f38ce3e77b9712934e78` | `MIT`; repository-root LICENSE applies; `license.workspace = true` |
| `valuable@0.1.1` | `github.com/tokio-rs/valuable` | `9efc29b6e58cef28f6566a47aa7e142a55fead77` / tag `v0.1.1` | crates.io index; `ba73ea9cf16a25df0c8caa16c51acb937d5712a8429db78a3ee29d5dcacd3a65`; vcs path `valuable` | `LICENSE` `ed60d479b8fd1f64e9cbc3de449a16a53ac1b3d1b6aeb9bf9d190a8e93061b44` | `MIT`; repository-root LICENSE applies |

All seven `.crate` archives were also SHA-256 verified against both the
Cargo.lock checksum and the manifest `crateChecksum`; the generator re-reads
their `.cargo_vcs_info.json` and verifies the recorded commit and vcs path.
The manifest's `legalAdvice` is `false`; OR expressions are preserved as
declared and **no license option is elected** by this inventory. `boringtun`
uses the exact crate-published commit, not the later tag commit; `r-efi` uses
the only official license-notice file shipped at that version (AUTHORS), not a
different version's LICENSE; `rsqlite-vfs` uses the exact crate-published
commit because no tag equals it.

## 3. `rune-a11y@0.0.1` review — remains UNKNOWN

Reviewed the pinned Rune checkout `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`
(the same rev as `desktop/rune-pin.json`):

- `Cargo.toml` (workspace) declares `license = "MIT"`;
  `crates/rune-a11y/Cargo.toml` inherits it (`license.workspace = true`), and
  the package declares no external `accesskit*` runtime/build dependency.
- `crates/rune-a11y/THIRD_PARTY_NOTICES.md` (SHA-256
  `9d913071222ef70d1c88f162256ff5b0e487eca5cfa70672f06ade2931828966`, also the
  recorded `desktop/licenses/RUNE-A11Y-THIRD_PARTY_NOTICES.md`) identifies
  derived/adapted portions:
  - **AccessKit** (`accesskit`, `accesskit_consumer`, `accesskit_macos`,
    `accesskit_windows`, `accesskit_atspi_common`, `accesskit_unix`,
    `accesskit_android`), copyright 2022-2026, **Apache-2.0 OR MIT**; scope per
    notice: macOS/Windows/Linux/Android bridges and accessibility tree/text
    semantics.
  - **Chromium** (accessibility role/attribute abstractions derived via
    AccessKit), copyright 2018, **BSD-style**; scope: role/attribute
    abstractions derived via AccessKit.
  - **kurbo** (2D geometry primitives `Point`, `Vec2`, `Size`, `Rect`,
    `Affine`), copyright 2018, **Apache-2.0 OR MIT**; scope: geometry
    primitives in `src/geometry.rs`.
- Reviewed pinned file hashes (full list in `runeA11yReview.reviewFiles` and
  `docs/status/evidence/min38/d6f/rune-a11y-review.txt`):
  - `Cargo.toml` `e33c2a65a763de3524c5c808fdab02f006aa164d5e8fc0922b3e656091546a3b`
  - `crates/rune-a11y/Cargo.toml` `b81ecc93c77ebb308d7b6ec84059b3909037f1ac549cb904963efaf920dc3e20`
  - `crates/rune-a11y/THIRD_PARTY_NOTICES.md` `9d913071222ef70d1c88f162256ff5b0e487eca5cfa70672f06ade2931828966`
  - `crates/rune-a11y/src/geometry.rs` `e1ff4ea0a717b29bc677fdce09d3973f2ef67ec1309a67ef37b73407decdb648`
  - `crates/rune-a11y/src/lib.rs` `9bcd73fef1695089283dfdcd84a2fb3de7528a7b74e9a827098c838b3eeeb8a3`
  - bridge module files under `src/{macos,windows,linux,android}/mod.rs` are
    hashed in the review record.
- **Why it remains UNKNOWN:** the pinned notice is the only derivation
  statement; it does not pin upstream AccessKit/Chromium/kurbo versions or
  commits, does not include their license texts, and describes derivation at
  feature/directory level rather than complete file-level boundaries. Reviewed
  source files do not carry per-file copyright/license headers (the notices are
  the evidence; e.g. `src/geometry.rs` has a module description but no
  copyright/license header). Chromium is called "BSD-style" without an SPDX
  identifier or full text in the pinned `rune-a11y` notice.
- Therefore no combined SPDX expression is invented:
  `candidateCombinedSpdxExpression = null`, `status = UNKNOWN`,
  `legalConclusion = false`. The identified portions and missing evidence are
  emitted as `runeA11yReview` in `THIRD_PARTY_INVENTORY.json` (also in
  `THIRD_PARTY_NOTICES.md`, `rune-a11y-review.txt`, and
  `rune-a11y-review.json`). This is a review mapping, not a legal conclusion.
  To clear it later, pin the exact upstream versions/commits and include
  hash-verified upstream license texts plus a reviewed file-level mapping
  (or an explicit reviewed SPDX/notice disposition); do not infer one here.

## 4. Generator / contract-test changes

- `.github/scripts/desktop_release_inventory.py`
  - New pinned manifest constants, schema/path validation, `.crate`
    `.cargo_vcs_info.json` reader, official raw GitHub URL derivation,
    raw/LF hash and byte checks, SPDX expression/option validation, and
    metadata/lock/archive verification.
  - Registry resolution order: matching manifest entry -> verify; invalid
    known key -> UNKNOWN; no entry -> existing crate-text fallback with an
    explicit "no verified pinned license provenance entry" reason when still
    UNKNOWN. Stale manifest entries and all provenance rejections are reported
    and block `--require-clear`.
  - New `runeA11yReview` mapping and `licenseProvenance` records;
    `licenseProvenance`/`runeA11yReview` are added to inventory policy/notices
    and SBOM component properties (manifest/commit/raw+LF hashes/SPDX options).
  - `--require-clear` remains fail-closed and additionally fails on provenance
    issues. Output `--verify-output` and deterministic bundles still pass.
- `.github/scripts/test-desktop-release-contract.sh`
  - Updated counts/assertions: 306 traceable, 1 UNKNOWN
    (`license:rune-a11y@0.0.1`), 0 registry UNKNOWN, gate still fails on the
    remaining UNKNOWN, `PASS=24`.
  - Independent checks recompute stored raw/LF hashes and compare URLs,
    commits, options, per-package provenance and SBOM properties.
  - New negative tests: missing manifest, missing entry, stale/wrong version,
    checksum mismatch, wrong declared license/SPDX options, hash tamper
    (manifest and stored text), missing stored text, wrong URL/repository
    (spoofed source), tampered `.crate` archive, and end-to-end
    `--require-clear` failure when a provenance entry is wrong or stale.
- New pinned inputs (owned beside the generator):
  `.github/scripts/desktop_license_provenance.json` (schema 1) and
  `.github/scripts/desktop_license_provenance/texts/**` (8 raw files) plus its
  `.gitattributes`. No existing desktop/minimal source or D5/D4/min37 files
  were touched.

## 5. Verification and evidence

Commands:

```sh
python3 .github/scripts/desktop_release_inventory.py \
  --output-dir docs/status/evidence/min38/d6f --verify-output
python3 .github/scripts/desktop_release_inventory.py \
  --output-dir /tmp/d6f-strict --require-clear        # expected fail-closed
PYTHONDONTWRITEBYTECODE=1 bash .github/scripts/test-desktop-release-contract.sh
```

Observed:

- Generator/`--verify-output`: **PASS**. Locked 307 = 50 Rune git + 254 registry
  + 3 workspace; **306 traceable**, **1 UNKNOWN** (rune-a11y); provenance entries
  7, verified 7, provenance issues 0, stale 0; `clear_for_release=false`.
- `--require-clear`: **exit 1**, `1 UNKNOWN license packages block stable and
  release` plus `rune-a11y@0.0.1` not traceable/no valid license. This is the
  intended fail-closed result while rune-a11y remains UNKNOWN; the gate was not
  bypassed.
- Contract test: **DESKTOP-RELEASE-CONTRACT RESULT: PASS=24** (includes the new
  provenance negatives and deterministic inventory/SBOM/license bundle checks).
- Generated inventory/SBOM/notices/licenses bundle/remaining-unknown/provenance
  sources/rune-a11y review and MANIFEST are under
  `docs/status/evidence/min38/d6f/`; MANIFEST verified by `shasum -a 256 -c`.

## 6. Blockers / not claimed

| Item | Status |
| --- | --- |
| `rune-a11y@0.0.1` effective license/notice | **UNKNOWN** — exact upstream versions/commits and license texts for AccessKit/Chromium/kurbo and complete file-level boundaries are not pinned in fe9b5cf; review mapping recorded, no candidate SPDX expression/legal conclusion asserted |
| `--require-clear` / Preview/stable license gate | **STILL FAILS CLOSED** because 1 UNKNOWN remains; no release/GA claim; Preview workflow is not unblocked |
| Registry package provenance | 7 packages confirmed via official upstream at exact published `.crate` vcs commits with raw stored text, raw+LF hashes, explicit SPDX options/scope and archive/lock/metadata checks; engineering evidence only, not legal advice |
| `r-efi` legal text completeness | Only official `AUTHORS` license-notice file exists at this version (MIT text verbatim; Apache/LGPL notices); no standalone LICENSE; OR options retained, no option election or legal conclusion |
| `boringtun` tag relation | Exact published crate commit `051c9d47...` used; tag `boringtun-0.7.1` is a later prepare commit with identical LICENSE hash — recorded, not hidden |
| Other MIN-38 work (arm64 Preview runtime validation by cmux, signing/notarization, release packaging) | **Not touched/claimed by this task**; parallel owner files preserved; MIN-38 not marked Done; no main/push/Linear/tag/Release change |
