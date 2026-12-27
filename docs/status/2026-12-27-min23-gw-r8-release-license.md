# MIN-23 (GW-R8) — Rust WireGuard-first Gateway Release license, packaging and signing/notarization audit

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-gw-r8-release-license` at
  `.agents/worktrees/dsh-pb2-gw-r8-release-license`
- **Base:** `main@3562649f78e4fbe9312a10be13e0c27c9a63b9c5` (includes MIN-29
  GW-R12 and MIN-39 profile lease work).
- **Status:** R8-A license/dependency audit + generated inventory/SBOM/notice
  bundle implemented; R8-B release docs/packaging/manifest/source mapping
  implemented and locally tested; R8-C macOS signing/notarization workflow
  configuration + dry-run/regression implemented, with **Apple credential/
  notarization/Gatekeeper acceptance BLOCKED/UNKNOWN** (no credentials, no
  signed artifact, no receipt fabricated). No main/push/Linear/tag/Release,
  no desktop/Rune or cmux MIN-34 worktree changes, no MIN-26 GA default switch.
- **Delivery commit:** the commit that adds this file (SHA reported to the
  supervisor in the final delivery).

## 0. Result

| Work item | Result |
| --- | --- |
| R8-A licensing/supply chain | Actual `minimal/Cargo.lock` + release target graph audited: **300 locked packages (3 workspace + 297 external)**; release graph union **258 (255 external + 3 workspace)**; aarch64 250, x86_64 252, Windows 245 unique; **42 lock-only external packages not in any release graph**. All external packages have declared license metadata; no GPL/AGPL-only Rust dependency in the release graph. Pinned `cargo-deny 0.22.3` gate rerun `advisories ok, licenses ok, sources ok`. Deterministic **inventory JSON**, **CycloneDX 1.5 SBOM** and **collected license-text bundle** generated and checked in. `UNKNOWN` license-text gaps (6) are explicit. |
| R8-B release docs/packaging | Archives now include `THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_LICENSES.md` alongside `LICENSE`/`THIRD_PARTY.md`/`uninstall.sh`; package/installer/uninstaller propagate them. Release workflow generates a verified `release-manifest.json` mapping source tag/version/full commit, all artifact checksums, license/SBOM/notice hashes and macOS signing reports; it rejects tampered checksums, missing notice/SBOM entries and any sing-box/GPL archive entry. Docs/README/Gateway guide/release notes draft updated to Rust WireGuard-first + external SingBox Beta compatibility GPL boundary + unsigned history. Historical tags/release notes untouched; no tag/release created. |
| R8-C macOS signing/notarization | Release workflow audited and gated: macOS tag builds require Developer ID Application credentials from CI secrets only; preflight fails before build when absent; signing script runs hardened-runtime `codesign --timestamp`, strict verification, `notarytool submit --wait` with Accepted check, `spctl --assess --type execute`, and writes a non-secret report. Raw CLI tarball records `stapling: not_applicable_raw_binary`. Local dry-run/fake-tool tests prove the command sequence and no secret leakage. **Actual signing/notarization/Gatekeeper is BLOCKED** (no Apple credentials); no signed release exists. |
| Verification | License/inventory/SBOM/notice determinism check, release-asset/signing regression (`PASS=9`), release-tag validator (`PASS=11`), mini Rust tests (43 + 8), clippy `-D warnings`, package build + archive/checksum/installer check, `rc-smoke` (`PASS=25 FAIL=0`), workflow YAML parse (PyYAML + Ruby) and semantic checks all pass. All in `docs/status/evidence/min23/` with `MANIFEST.sha256`. |

## 1. R8-A — License/supply-chain audit of the actual release graph

Generated artifacts (committed; `--check` verified in CI/release supply-chain
jobs):

- `minimal/THIRD_PARTY_INVENTORY.json` (208 KB) — all 300 locked packages:
  name/version, declared license, source/checksum/repository, direct flag,
  release-target membership, `inReleaseGraph`, license-file status, `deny.toml`
  allow-list/advisory policy, summary and `UNKNOWN` list. Lockfile SHA-256 is
  embedded; no clock/network/host paths.
- `minimal/THIRD_PARTY_SBOM.cdx.json` (175 KB) — CycloneDX 1.5 JSON for the
  255 external release-graph components (cargo purls, declared licenses, cargo
  checksums, repository refs, target properties). Deliberately deterministic
  (no timestamp/serialNumber); not an SPDX document.
- `minimal/THIRD_PARTY_LICENSES.md` (2.3 MB) — collected upstream
  `LICENSE*`/`COPYING*`/`NOTICE*`/`UNLICENSE*` texts from locked `.crate`
  packages: 458 files across 249 of 255 external release-graph crates
  (2,306,122 bytes LF-normalized source text); 6 crates with no shipped license file are
  marked **UNKNOWN** with declared expression/repository.
- `minimal/tools/generate_license_inventory.py` — deterministic generator with
  `--check`; reads Cargo metadata/tree, lockfile, `deny.toml`, locked `.crate`
  license files only.
- `minimal/THIRD_PARTY.md` — notice guide updated with current counts, generated
  artifacts, notice obligations and the 6 text gaps.
- `docs/legal/gateway-dependency-audit.md` — detailed audit record: shipped
  shape, direct deps, key transitive paths (`boringtun → x25519-dalek/
  curve25519-dalek/ring/zeroize`, `smoltcp → managed`, `hudsucker →
  hyper-rustls/rustls/aws-lc-rs/aws-lc-sys`, `rusqlite → libsqlite3-sys`,
  `qrcode`, `pcap`, `tun`), license obligations, SBOM/inventory methodology,
  and explicit UNKNOWN/BLOCKED conclusions.

**Actual counts:** locked 300 (3 workspace + 297 external); release graph union
258 (255 external + 3 workspace); 42 locked external packages not in any
release graph (`r-efi`, `fiat-crypto`, `wasm-bindgen`, `winapi`, etc. marked
`inReleaseGraph:false`); 30 distinct declared license expressions; missing
license metadata 0; missing release-graph license text 6 (`alloc-stdlib
0.2.4/0.3.0`, `asn1-rs-impl 0.2.0`, `boringtun 0.7.1`, `ioctl-sys 0.6.0`, `tun
0.5.5`). No GPL/AGPL-only expression in the release graph; `r-efi`/`fiat-crypto`
LGPL/BSD alternatives are not release reachable; `tun` WTFPL is macOS-only.

**Supply-chain gate:** pinned `/tmp/proxybot-r10c-tools/bin/cargo-deny` 0.22.3
(offline) with `deny.toml` and RustSec advisory DB revision
`bc59f0e1a3b483937cc168f612e1fee83e0216ec` (2026-12-24T13:07:25+01:00):
`advisories ok, licenses ok, sources ok` (exit 0). The existing time-boxed
`RUSTSEC-2026-0620` ignore (curve25519-dalek 4.1.3, AVX-512-only, expiry
2027-06-30) remains the only advisory exception. No new dependency, lockfile or
version change was made.

**sing-box/GPL boundary:** `git ls-files` contains no sing-box binary/source;
no archive contains a sing-box/GPL entry (verified by CI, package check and
the new manifest gate); the generated license bundle mentions sing-box only as
a text notice. The Rust-native WireGuard Release Candidate opt-in path does
not use sing-box; SingBox Beta compatibility invokes the operator-supplied,
unmodified external GPL-3.0 binary. Legacy `gateway start` default remains
SingBox Beta compatibility until MIN-26 (MIN-29 boundary; not flipped here).

## 2. R8-B — Release docs, packaging assets, checksums and provenance

- `minimal/package.sh` and `minimal/package.ps1` now copy the inventory, SBOM
  and license-text bundle into macOS tarballs and Windows ZIPs; package
  manifests in `.github/workflows/minimal-ci.yml` assert the new entries and
  still reject any `sing-box` entry. Windows package content check lists the
  new files.
- `minimal/install.sh` installs the new notices into `share/proxybot` for both
  local-archive and download paths; `minimal/src/maintenance.rs` update copies
  them into an existing `share/proxybot`; uninstall/fallback removes the share
  directory. `minimal/rc-smoke-test.sh` checks archive and installed new files.
- `.github/workflows/minimal-release.yml` publish job now generates
  `release-assets/release-manifest.json` via
  `.github/scripts/generate-release-manifest.py` after collecting artifacts and
  installers. The manifest records source tag/version/full commit, workflow,
  every artifact name/size/SHA-256, license/notice/SBOM/lock hashes, and
  per-target macOS signing reports; it verifies `.sha256` sidecars, required
  archive entries, forbidden sing-box/GPL entries, installer sidecars and
  signing-report fields, failing publish on any mismatch.
- Build jobs upload `dist/signing-report-<target>.json` (non-secret result only)
  with the archive; publish includes them and the manifest as assets.
  Windows is recorded as `unsigned` (no Authenticode configured).
- `.github/workflows/minimal-trial-build.yml` remains read-only, unsigned trial
  artifacts (not a signed/notarized Gateway Release).
- Docs updated: `README.md`, `README.zh-CN.md`, `minimal/README.md`,
  `docs/gateway-beta.md`, `docs/getting-started.md`, `docs/index.md`,
  `docs/status.md`, `docs/releasing.md`, `docs/release-checklist.md`,
  `docs/legal/sing-box.md`, `docs/roadmap.md`, plus new
  `docs/gateway-release-notes.md` (unpublished draft with asset/license/signing
  requirements) and `docs/legal/gateway-dependency-audit.md`. Historical
  `docs/status/2026-12-26-release-2.1.1.md`, `minimal/CHANGELOG.md` and all
  existing tags/releases were not rewritten; no tag or Release was created.
- Fixed a pre-existing release-tooling test failure exposed by the core/engine
  split: `.github/scripts/test-validate-release-tag.sh` looked for
  `RequestPage` only in `minimal/src/store.rs`; it now follows
  `crates/proxybot-core/src/request.rs` (and engine store if present). Without
  this fix the release validator test failed on `main@3562649`; after fix
  `RELEASE-VALIDATION RESULT: PASS=11`.

Local package evidence: `sh minimal/package.sh` succeeded; archive entries are
`proxybot`, `LICENSE`, `THIRD_PARTY.md`, `THIRD_PARTY_INVENTORY.json`,
`THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_LICENSES.md`, `uninstall.sh`;
`shasum -a 256 -c` OK; no sing-box/GPL entry; `PROXYBOT_LOCAL_ARCHIVE` install
placed all notices in `share/proxybot`; `sh minimal/rc-smoke-test.sh` passed
`PASS=25 FAIL=0`. Local archive checksum/size are in
`docs/status/evidence/min23/artifact-digests.txt` (not a published asset;
`minimal/dist` is gitignored).

## 3. R8-C — macOS release workflow signing/notarization audit and dry-run

**Before this work:** the release workflow built a raw binary and tarred it
with notices; there was no `codesign`, hardened runtime, `notarytool`,
`stapler` or `spctl` step and no signing secret references. Published 2.0.0 and
2.1.1 macOS assets are unsigned/unnotarized history; Windows had no Authenticode
step.

**After (MIN-23):**

- `.github/workflows/minimal-release.yml` macOS `build` matrix jobs bind secrets
  only as **step-level `env`** on the two approved steps: the preflight step
  gets the six required secret names for an existence-only check, and the sign
  step gets the six required values plus optional `MACOS_SIGNING_IDENTITY`.
  The `build` job has **no job-level `env`**, and checkout/verify/Setup
  Rust/cache/cargo build/package/upload steps contain no secret references;
  therefore cargo, crate `build.rs` scripts and package/test steps never inherit
  Developer ID P12 passwords, notary P8 or other signing material.
  - `MACOS_DEVELOPER_ID_P12_BASE64`
  - `MACOS_DEVELOPER_ID_P12_PASSWORD`
  - `MACOS_KEYCHAIN_PASSWORD`
  - optional `MACOS_SIGNING_IDENTITY`
  - `APPLE_NOTARY_KEY_ID`, `APPLE_NOTARY_ISSUER_ID`,
    `APPLE_NOTARY_KEY_P8_BASE64`
- `.github/scripts/macos-signing-preflight.sh --require` runs before any Rust
  build; missing secret names or macOS tools produce
  `MACOS_SIGNING_STATUS: BLOCKED` and non-zero, so no unsigned tag build can
  reach publish. It only checks variable NAME presence; values are never
  printed. `--dry-run` (default) reports BLOCKED/READY with exit 0 for local
  readiness checks.
- `.github/scripts/macos-sign-and-notarize.sh` creates a temporary keychain,
  imports the P12 through stdin-decoded temp files, signs
  `codesign --force --options runtime --timestamp --keychain ... --sign ...`,
  verifies `codesign --verify --strict --verbose=2` and a runtime flag, decodes
  the App Store Connect API key via stdin into a chmod-600 temp file, creates a
  zip via `ditto`, runs `xcrun notarytool submit --wait --output-format json`
  with an `Accepted` check, runs `spctl --assess --type execute --verbose=4`,
  and writes a non-secret JSON report (`hardenedRuntime`, `codesignVerify`,
  `notarization`, `gatekeeper`, `stapling: not_applicable_raw_binary`,
  `status: signed-notarized-verified`). Trap cleans keychain/temp files.
- Raw CLI tarball has no `.app`/DMG/pkg bundle to staple; the script records
  `stapling: not_applicable_raw_binary` and does not claim a stapler receipt.
  Apple's acceptance of a bare-Mach-O zip by notarytool is **UNKNOWN** until a
  real credential run; if rejected, a future `.pkg`/`.app`/DMG artifact with
  `stapler validate` is required. This is documented in `docs/releasing.md`,
  `docs/gateway-release-notes.md`, `docs/legal/sing-box.md` and the audit.
- Tests: `.github/scripts/test-release-assets-and-signing.sh` (run in CI test
  job) covers preflight blocked/ready, fake-tool sign/notarize/verify command
  sequence, no secret in output/report, deterministic manifest
  tag/commit/checksum/license/signing mapping, tamper rejection, sing-box entry
  rejection, workflow secret/gate reference checks and trial unsigned guard.
  It never contacts Apple and never uses real credentials.
- `minimal-ci.yml` test job runs the new asset/signing test; CI and release
  supply-chain jobs run `generate_license_inventory.py --check` after
  `cargo fetch` (Python 3.12 setup added).

**BLOCKED in this environment:** running
`env -u MACOS_DEVELOPER_ID_P12_BASE64 ... bash .github/scripts/macos-signing-preflight.sh --dry-run`
prints `MACOS_SIGNING_STATUS: BLOCKED` with the six missing CI secret names
(see `docs/status/evidence/min23/signing-preflight-blocked.txt`). No Developer
ID/notary credentials were read, no Keychain/Apple service was contacted, no
signature or notarization/Gatekeeper receipt exists. A signed Gateway Release
is not claimed; published 2.0.0/2.1.1 assets remain unsigned/unnotarized.

## 4. Evidence and gates (`docs/status/evidence/min23/`)

| Gate | Result |
| --- | --- |
| `cargo deny --offline --manifest-path minimal/Cargo.toml --config deny.toml check advisories licenses sources` | exit 0: `advisories ok, licenses ok, sources ok` |
| `python3 minimal/tools/generate_license_inventory.py --check` | exit 0: `LICENSE_INVENTORY_CHECK: OK`, `locked=300 external=297 release_union=258 release_external=255 missing_text=6` |
| `bash .github/scripts/test-release-assets-and-signing.sh` | exit 0: `RELEASE-ASSETS-AND-SIGNING RESULT: PASS=9` |
| `bash .github/scripts/test-validate-release-tag.sh` | exit 0: `RELEASE-VALIDATION RESULT: PASS=11` (after Following RequestPage to core) |
| `cargo test --locked --manifest-path minimal/Cargo.toml` | exit 0: main 43 passed + `tests/min39_profile` 8 passed, 0 failed |
| `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets --no-deps -- -D warnings` | exit 0 |
| `sh minimal/package.sh` | exit 0; archive/checksum/forbidden scan/install propagation verified |
| `sh minimal/rc-smoke-test.sh` | exit 0: `SMOKE RESULT: PASS (PASS=25 FAIL=0)` |
| Workflow YAML parse (PyYAML `safe_load` + Ruby YAML) | exit 0 for release/trial/CI workflows; jobs release `[validate, supply-chain, build, build-windows, publish]` |
| Workflow semantic checks (YAML) | PASS secret env mapping, **no job-level secret env; secrets only on step-scoped preflight/sign env (preflight six required, sign six required + optional identity); Build/Package/Setup Rust/Cache cargo/Upload contain no secret references**, preflight < build < sign < package, signing report upload, publish manifest, tag-only, trial unsigned/read-only |
| `macos-signing-preflight.sh --dry-run` with env unset | `MACOS_SIGNING_STATUS: BLOCKED`, missing CI secret names listed; exit 0 dry-run (tested `--require` non-zero in regression) |
| `git ls-files`/archive/ inventory sing-box audit | no tracked sing-box binary/source; no archive sing-box/GPL entry; no sing-box package in inventory |

Minimal full fmt note: `cargo fmt --manifest-path minimal/Cargo.toml --check`
still exits 1 for pre-existing drift in `src/main.rs` (11 hunks),
`src/maintenance.rs` (10), `src/sniff.rs` (3), `src/tun_probe.rs` (4) = 28
hunks; our maintenance edit stays within the existing drift set and no new
drift file was introduced. `git diff --check` passed. Evidence files are
listed/hashed in `docs/status/evidence/min23/MANIFEST.sha256`.

## 4.1 Supervisor review follow-up — step-scoped signing secrets

The first delivery (`b4d15d3`) placed the seven signing/notarization secrets in
the macOS `build` job-level `env`. The supervisor flagged that cargo build,
third-party crate `build.rs` scripts, caching and package/upload steps could
inherit those secrets, exposing the supply chain. The follow-up commit fixes
this:

- Removed the `build` job-level `env` block entirely. The six required
  secret references are placed only on the
  `Verify Apple Developer ID signing/notarization credentials are configured`
  step (existence-only preflight); all six required plus optional
  `MACOS_SIGNING_IDENTITY` are placed only on the
  `Sign with Developer ID Application (hardened runtime), notarize and verify`
  step. No checkout, Setup Rust, Cache cargo, Build, Package, or Upload step
  contains a secret reference.
- `.github/scripts/test-release-assets-and-signing.sh` now parses the release
  workflow with PyYAML (`yaml.safe_load`) and asserts: no job-level `env`
  contains `secrets.`; the build job has no job-level `env`; only the two
  approved steps bind secrets, in order; each binding maps exactly to its own
  `${{ secrets.NAME }}`; preflight env is exactly the six required names; sign
  env is the six required plus optional identity; protected steps contain no
  secret references; all other job/step structures contain no secret refs.
  `.github/workflows/minimal-ci.yml` installs pinned `pyyaml==6.0.3` for this
  assertion. YAML parsing is also verified with PyYAML and Ruby in evidence.
- The follow-up commit is the commit that adds this section; its SHA is
  reported to the supervisor in the final delivery (do not reuse `b4d15d3`).
  Evidence: `release-assets-test.txt` (new YAML security PASS),
  `workflow-yaml.txt` / `workflow-yaml-ruby.txt`,
  `workflow-semantic-check.txt` and `secret-scope-audit.txt` (build job env
  absent; only preflight/sign steps bind secrets).
- Actual Apple credentials/signing/notarytool/Gatekeeper/clean external Mac
  remain **BLOCKED/UNKNOWN**; no tag/release was created and main/push/Linear
  were not touched.

## 5. Blockers / UNKNOWN (must not be reported as passed)

1. **Apple Developer ID Application signing / notarization:** `BLOCKED` — CI
   secrets above are absent; no signed/notarized artifact exists. Required
   evidence: real tag run with secrets, preflight READY, codesign runtime
   verification, `notarytool` Accepted, `spctl` accepted, signing reports +
   manifest in the published release.
2. **Apple notary acceptance of a bare Mach-O CLI zip:** `UNKNOWN` — only
   fake-tool command-order dry-run performed; if rejected, a `.pkg`/`.app`/DMG
   artifact with `stapler validate` is required.
3. **Clean external macOS Gatekeeper install/launch:** `BLOCKED/UNKNOWN` — needs
   the signed/notarized artifact and an external Mac; no browser/quarantine or
   terminal-path Gatekeeper receipt claimed.
4. **Physical external-Mac/Intel/Windows/phone Gateway acceptance (and MIN-24
   physical evidence):** not executed; CI/dry-run/fake-tool tests are not
   physical-device acceptance.
5. **Windows Authenticode/SmartScreen:** not configured; manifest records
   `unsigned`.
6. **Qualified GPL-3.0/third-party legal review:** not performed; 6 license
   text `UNKNOWN` packages listed above. Generated bundle/inventory is an
   engineering artifact, not legal advice or completed clearance.
7. **MIN-26 GA default switch:** not performed; `gateway start` default remains
   SingBox Beta compatibility; the release binary is Rust-WireGuard-first and
   ships the explicit RC opt-in path.

## 6. Residual risks

- Generated license texts come from the crate packages as declared by Cargo;
  upstream copyright/notice details may still require counsel review. The 6
  packages without shipped license files (`boringtun` especially) need
  upstream text review before external/commercial distribution.
- CycloneDX 1.5 SBOM uses declared metadata and cargo checksums; it is not a
  signed/provenance-attested SBOM and does not include dev-only lock packages
  (flagged in the inventory).
- Signing workflow is configured but unexecuted with real Apple credentials;
  the first credentialed tag run may expose notary format/identity/toolchain
  issues. The workflow fails closed at preflight/build/sign/manifest gates.
- Advisory scan is pinned to the recorded RustSec revision (CI fetches latest);
  `RUSTSEC-2026-0620` remains time-boxed to 2027-06-30.
- Windows package script was updated but not locally executed on macOS; hosted
  Windows CI covers it in future runs. No Windows signing/Authenticode is
  configured.
- Historical published 2.0.0/2.1.1 assets and release notes are unchanged and
  remain unsigned/unnotarized; this report does not rewrite that history or
  claim a new publication.

Wait for supervisor review after delivery.
