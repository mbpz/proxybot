# MIN-38 D6-G — Real arm64 Preview local runtime verification

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d6g-arm64-preview` at
  `.agents/worktrees/claude-pb2-d6g-arm64-preview`
- **Base:** `main@2872914a854c8ff8912dbfb5f30b5d39d3f53d57` (D4/D5/D6-E accepted
  on main). D6-G adds only `desktop/scripts/d6g-arm64-preview-gate.py`, this
  report, and `docs/status/evidence/min38/d6g/`; the compiled product source is
  `main@2872914` (no `desktop/src` or Cargo manifest/lock change).
- **Status:** **D6-G local real arm64 Preview verification PASS; independently
  reviewed and merged into `main` at `21bdb93`. NOT A RELEASE / MIN-38 NOT DONE.** This is a local temporary
  extracted-bundle direct launch, **not** a clean external Mac install and not
  a signing/notarization/Gatekeeper or release-publication claim.
- **Isolation:** read-only use of current
  `.github/scripts/desktop_release_inventory.py`,
  `.github/scripts/desktop_release_package.py`,
  `.github/workflows/desktop-preview-release.yml` and existing
  `desktop/scripts/{headless,d4-traffic,d5-headless}-gate.sh`. No edit to
  `desktop_release_inventory.py`, `desktop/src/**`, `desktop/tests/**`, D5/D4
  source or evidence, `minimal/`, or formal `desktop/target`/`desktop/artifacts`.
  The implementation work made no main/push/Linear/tag/Release change and no
  artifact publication occurred; the supervisor merged and pushed the accepted
  verification only.

## 1. Result

| Item | Result |
| --- | --- |
| Host/toolchain | native macOS 27.3.1 arm64; `rustc 1.100.1 (20ddd0171 2026-11-25) (Homebrew)`; `cargo 1.100.1` |
| Build | `cargo build --release --locked --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml`; temporary `CARGO_TARGET_DIR`; 2m19s; exit 0 |
| Binary | `proxybot-desktop-spike`, **58,414,816 bytes (56 MiB)**; SHA-256 `b84373157feeb7a3c604a40e0352adabf29434355e18d3c03f9e36f9883c8d5c`; `file`: Mach-O 64-bit executable arm64; `lipo`: Non-fat, architecture arm64; thin `MH_MAGIC_64`/`ARM64`/`EXECUTE` (not fat) |
| Inventory (local only) | current generator, **without** `--require-clear`; 307 lock packages = 50 Rune git + 254 registry + 3 local; **299 traceable, 8 UNKNOWN explicitly preserved** (7 registry no-text + `rune-a11y`); 199 unique normalized texts; 208 bundle files; 306 SBOM components; lock SHA-256 `d564d837f67269c3441fa715d3c9be9b9555a9ff4951a5151ae86ac1541b3ead`; Rune rev `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` |
| Package/verify | current packager `package` + `verify` PASS into temp dir; synthetic local tag `desktop-v0.0.1-preview.1`, commit recorded `2872914a...`; archive `proxybot-desktop-0.0.1-preview-macos-arm64.tar.gz`, 24,279,546 bytes, SHA-256 `39830d9bd28ebe9a168c9da6a09d1f16077f4ffe669c9ffe13492a1162ea855c`; **424** manifest file records independently hash-verified |
| Bundle identity | `ProxyBot.app`, `com.proxybot.desktop`, executable `ProxyBot`, `ProxyBot Preview`, version `0.0.1` (both plist version keys), min macOS `13.0`, `APPL`; `NSHighResolutionCapable=true`; Info.plist structure checked; **no icon resources — explicit gap** |
| License/SBOM/notice bundle | all 424 archive files and 208 generated bundle files verified against inventory/manifest hashes; top-level and Resources copies identical; six pinned Rune/Inter/Plex/A11y/SVG texts verified; notices/`THIRD_PARTY_LICENSES.md`/inventory/SBOM hashes match manifest; 8 UNKNOWN preserved; no legal-clearance claim |
| Unsigned status | manifest `status=unsigned-preview-not-notarized`, `unsigned=true`, `notarized/stapled/gatekeeper=false`; `RELEASE-STATUS.txt` explicitly says UNSIGNED PREVIEW/NOT DEVELOPER ID SIGNED/NOT NOTARIZED/NOT STAPLED/NOT GATEKEEPER-VERIFIED; no `_CodeSignature` or provisioning profile in bundle |
| Real bundle launch | direct launch of extracted `ProxyBot.app/Contents/MacOS/ProxyBot` with temp `PB2_DATA_DIR` and loopback ports; startup + reacquire + D3/D4/D5 headless gates all PASS |
| Lease/ports | after each direct launch: profile lock released (OS lock reacquirable), proxy/transparent loopback ports re-bindable, second launch on same profile/ports succeeds; status `phase=stopped`, `bridge_joined=true`, `tasks_stopped=true`, `bridge_closed=true`, `quit_cleanup_count=1`, `tasks_started=1` |
| Contract test | existing suite still PASS=23 (read-only; no release/package script modifications) |
| Evidence | `docs/status/evidence/min38/d6g/` (55 files; MANIFEST.sha256 lists the 54 evidence files excluding itself and verifies clean); no binary/archive or host absolute paths committed |

## 2. Build and binary inspection

Actual build command (with temporary target directory; never
`desktop/target` or `desktop/artifacts`):

```sh
CARGO_TARGET_DIR=<temp-target> cargo build --release --locked \
  --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml
```

Evidence: `build/cargo-build.log`, `build/build-record.json`,
`binary-inspection.txt`, `binary-inspection.json`, `environment.txt`.

- Host `uname -m`/platform is arm64; Rust target libdir for
  `aarch64-apple-darwin` was present (Homebrew Rust, no rustup).
- Binary magic `0xfeedfacf`, cputype `0x0100000c` (arm64), filetype
  `MH_EXECUTE (2)`, 36 load commands; `file` reports `Mach-O 64-bit executable
  arm64`; `lipo -info` reports `Non-fat file ... architecture: arm64`;
  `otool -hv` reports `MH_MAGIC_64 ARM64 ALL EXECUTE`.
- Extracted bundle executable SHA-256 equals the built binary SHA-256; the
  binary was not rebuilt from a different commit.

## 3. Bundle, license/SBOM/notice and unsigned validation

Evidence: `package/` (manifest, release status, Info.plist, archive file list,
logs), `bundle-validation.json`, `inventory/`, `package/verify.log`.

- Bundle identity/Info.plist keys: `CFBundleIdentifier=com.proxybot.desktop`,
  `CFBundleExecutable=ProxyBot`, `CFBundleName=ProxyBot`,
  `CFBundleDisplayName=ProxyBot Preview`, `CFBundlePackageType=APPL`,
  `CFBundleShortVersionString=CFBundleVersion=0.0.1`,
  `CFBundleInfoDictionaryVersion=6.0`, `LSMinimumSystemVersion=13.0`,
  `NSHighResolutionCapable=true`.
- **Icon gap:** Info.plist has no `CFBundleIconFile` or `CFBundleIconName` and
  the bundle contains no `.icns` file. This is recorded as an explicit
  D6 skeleton/packager gap; D6-G does not modify the packager.
- Archive sidecar hash matches the archive; manifest declares 424 files; D6-G
  independently rehashed every extracted file and verified the extracted file
  set exactly equals the manifest. The packager's own `verify` independently
  returned `DESKTOP_PREVIEW_VERIFY: PASS` (unsigned Preview channel).
- Generated license/notice bundle: `THIRD_PARTY_INVENTORY.json` (schema 2),
  `THIRD_PARTY_SBOM.cdx.json` (CycloneDX 1.5, 306 components),
  `THIRD_PARTY_NOTICES.md`, `THIRD_PARTY_LICENSES.md`, root `LICENSE`,
  `licenses/` (6 byte-verified pinned copies plus normalized
  `licenses/texts/<sha256>.txt`), top-level and
  `ProxyBot.app/Contents/Resources/` copies byte-identical. All 208 inventory
  bundle file records verified; manifest hashes for notices/licenses/inventory/
  SBOM match (`thirdPartyNoticesSha256=01d56ff7...`,
  `thirdPartyLicensesSha256=1c1e0d9e...`,
  `inventorySha256=632a0d96...`, `sbomSha256=4787a275...`).
- Rune obligations remain intact: `rune-svg` MIT AND BSD-3-Clause,
  `rune-text-fonts` MIT AND OFL-1.1 with Inter/IBM Plex, root Rune
  LICENSE/THIRD_PARTY_NOTICES; `rune-a11y` stays UNKNOWN with its AccessKit/
  Chromium/kurbo notice. The **8 UNKNOWN** packages are preserved and listed in
  `inventory/inventory-summary.json` / `bundle-validation.json`:
  `alloc-stdlib@0.2.4`, `alloc-stdlib@0.3.0`, `asn1-rs-impl@0.2.0`,
  `boringtun@0.7.1`, `r-efi@7.2.0`, `rsqlite-vfs@0.2.0`, `valuable@0.1.1`,
  `rune-a11y@0.0.1`. No `--require-clear` was run for this local verification;
  the Preview/stable license gate remains fail-closed and nothing was published.
- Unsigned-preview contract: manifest signing flags are `unsigned=true`,
  `notarized/stapled/gatekeeper=false`; `RELEASE-STATUS.txt` contains the
  explicit unsigned/not-notarized/not-stapled/not-Gatekeeper-verified markers;
  no `_CodeSignature/` and no `embedded.provisionprofile`.
- Informational `codesign -dv` inspection (never a signing claim): the arm64
  executable carries a linker-generated **ad-hoc** signature
  (`Signature=adhoc`, `flags=0x20002(adhoc,linker-signed)`), `TeamIdentifier=not
  set`, `Info.plist=not bound`, `Sealed Resources=none`, and no
  `Authority=Developer ID` line. No Developer ID signing, hardened runtime,
  notarization, stapling or Gatekeeper acceptance is claimed.

## 4. Real arm64 bundle headless launch

Evidence: `launch-validation.json`, `startup/`, `reacquire/`, `d3-headless/`,
`d4-traffic/`, `d5-headless/`.

All launches use the **extracted** bundle executable from a temporary unpack
directory, a fresh temporary `PB2_DATA_DIR`/`PROXYBOT_DATA_DIR`, loopback-only
ports (`PB2_BIND_LOOPBACK=1`, free 127.0.0.1 proxy/transparent ports), and
`PB2_SPIKE_HEARTBEAT_MS=0` / zero refresh delays. No host Gateway host program
is configured. This is a direct executable invocation from a temp extraction;
**LaunchServices/Finder/Spotlight, clean external Mac install, Gatekeeper and
system installation are not tested or claimed.**

- **Startup direct launch:** `desktop/scripts/d6g-arm64-preview-gate.py` ran
  the extracted `ProxyBot.app/Contents/MacOS/ProxyBot` headlessly to a real
  PNG/tree/status. Tree had no warnings and contained `app-root`, nav keys,
  `bridge-status`, and a ready/empty Traffic page. Status: `backend=proxybot-
  engine`, `backend_error_kind=null`, `phase=stopped`, `bridge_joined=true`,
  `tasks_stopped=true`, `bridge_closed=true`, `quit_cleanup_count=1`,
  `tasks_started=1`, `route=traffic`, 920x720 window, `setup_ms=22`,
  `first_poll_ms=264`. Temp profile files were `ca.key`, `ca.pem`,
  `history.sqlite`, `profile.lock`, `rules` (no `profile.json` discovery
  publication, consistent with D3 having no local Web/CA discovery listener).
- **Lease/ports release and reacquire:** after startup exit, the OS profile lock
  was released (checked with `flock`/`lockf` reacquisition on
  `profile/profile.lock`) and both loopback ports were re-bindable. A second
  launch on the **same profile and same ports** successfully reacquired the
  lease, rendered ready Traffic again, returned real `proxybot-engine` status,
  and exited with the lock released and ports re-bindable again.
- **D3 headless gate** (`desktop/scripts/headless-gate.sh`, read-only) against
  the extracted bundle: PASS — startup/Traffic, 10k-row SQLite fixture,
  scripted typing/IME/paste/copy diagnostics, navigation, confirm-clear; setup
  tree contained the real `proxybot-engine` marker; 3 PNGs valid.
- **D4 traffic gate** (`desktop/scripts/d4-traffic-gate.sh`, read-only) against
  the extracted bundle: PASS — regular `920x720` and narrow `640x520`, typed
  filter/detail/pause/older/HAR export; status backend `proxybot-engine`,
  phase `stopped`, bridge joined/stopped and cleanup complete.
- **D5 headless gate** (`desktop/scripts/d5-headless-gate.sh`, read-only)
  against the extracted bundle: PASS — Devices/Gateway/Setup rooted in the real
  engine: device seed/list/rename/revoke; Gateway real status with typed
  `Unsupported` start error when no host program is configured (no fabricated
  `health=running`); Setup real CA/peer add with one-time delivery hidden by
  default, explicit scratch show not committed, cleared before final capture;
  secret scan clean (no `PrivateKey` in trees/status). Each case reported
  `backend=proxybot-engine`, `phase=stopped`, `bridge_joined/tasks_stopped/
  bridge_closed=true`, `quit_cleanup_count=1`.

## 5. Blockers, gaps and non-claims

- **BLOCKED/not claimed:** clean external Mac install/launch/upgrade/uninstall;
  LaunchServices/Finder/Spotlight open; Apple Gatekeeper acceptance;
  Developer ID signing/hardened runtime/notarization/stapling; real signed
  release or notarization receipt; Windows x64 runtime/window/Preview artifact
  and Windows signing; physical iPhone/Android/desktop WireGuard onboarding and
  handshake; privileged root/TUN/pf/launchd/WireGuard Gateway start/stop.
- **GAP:** app icon resources are absent from Info.plist/bundle (no
  `CFBundleIconFile`, `CFBundleIconName`, or `.icns`); not fixed here because
  D6-G only validates and the packager is not modified.
- **BLOCKED license gate:** 8 `UNKNOWN` packages remain explicitly listed;
  local package/verify is allowed for this non-published validation, but
  `--require-clear` and Preview publication remain fail-closed. This is an
  engineering verification, not legal advice/legal clearance.
- **NOT DONE:** MIN-38 Done, release tag/Release/GA/publication, MIN-26 default
  switch. No packager bug was found during this validation; only the explicit
  icon-resource gap and informational ad-hoc linker signature were observed.

## 6. Reproduction and evidence

```sh
# Full rebuild-and-verify (temporary target dir, never formal artifacts):
python3 desktop/scripts/d6g-arm64-preview-gate.py --build \
  --target-dir <temp-target> \
  --output-dir docs/status/evidence/min38/d6g

# Or verify an already-built arm64 binary:
python3 desktop/scripts/d6g-arm64-preview-gate.py \
  --binary <temp-target>/aarch64-apple-darwin/release/proxybot-desktop-spike \
  --commit 2872914a854c8ff8912dbfb5f30b5d39d3f53d57 \
  --output-dir docs/status/evidence/min38/d6g
```

- Evidence directory: `docs/status/evidence/min38/d6g/` (55 files) with
  `MANIFEST.sha256` listing the 54 evidence files excluding itself (rebuilt and
  sanitized by the gate; verify with
  `(cd docs/status/evidence/min38/d6g && shasum -a 256 -c MANIFEST.sha256)`).
- No archive/binary, temp profile, CA key, peer secret, host absolute path or
  signing receipt is committed. The synthetic local tag/commit in the manifest
  are test metadata only; no tag or Release exists.
- Final branch commit SHA is reported in the handoff message; the worktree is
  clean after the D6-G commit.
