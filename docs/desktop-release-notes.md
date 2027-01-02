# ProxyBot Desktop — open-source community Preview release notes

- **Date:** 2027-01-01 (0.0.2 Preview 3 published)
- **Status:** **OPEN-SOURCE COMMUNITY PREVIEW — UNSIGNED, NOT DEVELOPER ID
  SIGNED, NOT NOTARIZED, NOT STAPLED.** This is not a stable/GA release and is
  not submitted to the App Store. No Apple trust, Gatekeeper acceptance,
  signing, notarization, clean-external-Mac or Windows runtime claim is made.
- **Current published Preview:**
  [`desktop-v0.0.2-preview.3`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3)
  was published as an unsigned GitHub prerelease on 2027-01-01T09:44:47Z by
  run `53118833962`, peeling to commit
  `8b198bfe64dd522fab857a9bf60aa1d65d67a693`. It bundles the same-commit Lite
  2.3.1 Gateway sidecar. The only public Release asset is
  `proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz`, SHA-256
  `731d3cff001e81586ef1a325db6d743049eca8a4c70e9baefd60d522c7400c78`.
  It is not Developer ID signed, not notarized, not stapled, not Gatekeeper
  accepted and not stable/GA/Apple-trusted.
  [`desktop-v0.0.2-preview.2`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.2)
  remains immutable and bundled Lite 2.3.0.
  `desktop-v0.0.2-preview.1` (2026-12-31, commit `3cb4e40`) remains immutable;
  it bundled Lite 2.2.0 and was used for the verified `0.0.1` → `0.0.2` upgrade.
  `desktop-v0.0.1-preview.5` (2026-12-29, commit `acb8f2b`) is the prior published
  Preview and remains the immutable baseline for the verified `0.0.1` → `0.0.2`
  upgrade. `preview.4` (2026-12-27) is older still.
  `preview.1` produced no Release because its macOS metadata-fetch gate failed;
  `preview.2` is superseded because its `.app` lacked a valid bundle signature.
- **Channel / tag:** `desktop-vX.Y.Z-preview.N` (Preview prerelease only).
  Stable `desktop-vX.Y.Z` and the D6-K
  credential-gated signed dry-run remain separate and fail closed.
- **Source mapping:** CI verifies the internal release manifest, checksums,
  license/SBOM policy and tag commit before publishing only the installation
  archive. Exact evidence is recorded in the release report; never substitute
  another commit or artifact.

## 0.0.3 Preview 1 update

This is the next unsigned open-source community Preview. It packages the
productized Rune Desktop shell, task-oriented setup flow, bundled Gateway
sidecar/helper/sing-box materials, and the refreshed English/Chinese user
documentation. The package remains ad-hoc/unsigned and is not notarized or
Gatekeeper accepted. The Preview workflow publishes the arm64 installation
archive generated from the annotated tag commit; its exact run and SHA-256 are
recorded by the hosted release job rather than inferred from an older build.

## 0.0.2 Preview 3 update

Preview 3 keeps the 0.0.2 GUI and same shared engine/profile behavior while
bundling Lite 2.3.1. The visible product change is the beginner onboarding:
the in-app guide opens with five live-state HTTP-proxy steps, keeps Gateway as
a conditional choice for apps that ignore the proxy, and leaves WireGuard and
internal diagnostics in advanced product pages. The Chinese beginner manual
matches the in-app flow.

The package remains an unsigned community Preview. Exact annotated tag commit,
release run, archive SHA-256 and downloaded-asset verification are recorded in
[the 2.3.1 / Preview 3 release report](release-2.3.1-preview3.md).

## 0.0.2 Preview 2 update

`desktop-v0.0.2-preview.2` was published by GitHub Actions run `53102427158`
from annotated tag commit `b2e2b32e5c995b45b88d2e93606af96cfc68c04b`.
The arm64 archive SHA-256 is
`673a0ac1849d4ac950b010ff20a49c043dd887474ff448ca2b8d4830a070f69c`.
The workflow verified the Preview manifest, checksums, license/notice/SBOM
bundle, ad-hoc unsigned labels and bundled Lite 2.3.0 arm64 sidecar before
publishing. Windows x64 remains compile-only with no Desktop artifact.

Preview 2 is a hosted-CI package and signing/content verification result, not a
new physical-device or clean-external-Mac acceptance run. The previous
`0.0.1` → `0.0.2` upgrade evidence remains bound to Preview 1 and is not
retroactively attributed to Preview 2.

## 0.0.2 Preview 1 baseline

`desktop-v0.0.2-preview.1` was published by GitHub Actions run `52921276279`
from the owner-approved annotated tag and commit `3cb4e40`. The workflow built,
verified and published the arm64 archive; its SHA-256 is
`f41eacd3d8a74607cc97f640a0ba461d3cbc63f167b0e6c96d76c71bc66087cb` and all
437 manifest-listed files matched their recorded bytes and hashes. The GUI
reports bundle version `0.0.2`; the bundled sidecar reports `proxybot 2.2.0`.
The bundle remains an unsigned community Preview with an ad-hoc integrity
signature only.

The published artifact was used for a real isolated upgrade from
`desktop-v0.0.1-preview.5`: the installer returned `action=upgraded`, the
new bundle launched on the same profile and exited cleanly, and the profile
CA public/private files, `history.sqlite` and a user sentinel remained
byte-for-byte identical before upgrade, after installation and after launch.
This makes `0.0.2` the current upgrade target while Preview.5 remains the
immutable `0.0.1` baseline.

## What this community Preview is

The project owner has chosen an open-source community edition that users can
download, verify, install and use without Apple Developer ID credentials. The
Preview contains the arm64 `ProxyBot.app`, the desktop shell binary, the full
license/notice/SBOM bundle, `RELEASE-STATUS.txt` and the deterministic release
manifest. Previews built with MIN-53 also bundle the arm64 minimal CLI at
`ProxyBot.app/Contents/Resources/bin/proxybot` for Gateway control. Windows x64
remains compile-only boundary evidence; no Windows Preview artifact is
published.

The `.app` bundle is **ad-hoc signed for local integrity only** (identifier
`com.proxybot.desktop`, including `_CodeSignature/CodeResources`). This makes
the downloaded bundle structurally valid and launches after the user explicitly
clears quarantine from that app. It is **not** Developer ID signed, not
notarized and not Gatekeeper accepted. `desktop-v0.0.1-preview.2` had only the
linker signature on its executable and its app bundle failed strict
`codesign --verify`; use `preview.3` or newer instead.

## Bundled Gateway CLI sidecar (MIN-53)

The Preview workflow builds the arm64 minimal ProxyBot CLI and embeds it at
`ProxyBot.app/Contents/Resources/bin/proxybot`. The packager records its
`kind=bundled-lite-cli-sidecar`, path, bytes, SHA-256 and executable flag in
`release-manifest.json`, keeps mode `0755` in the archive, and includes it in
the ad-hoc bundle signature. `verify` rejects a missing, non-executable,
non-arm64, hash/bytes-mismatched or untracked sidecar; the community artifact
policy verifies the same metadata and archive mode.

Desktop Gateway control resolves a usable explicit
`PROXYBOT_GATEWAY_HOST_PROGRAM` first, otherwise the current bundle's
`Contents/Resources/bin/proxybot`. The old
`gateway host program is not configured` error is limited to development builds
without a sidecar and without that override.

- **WireGuard (Release Candidate, opt-in):** Start/Stop use the bundled CLI.
  Start requires a peer configured in Setup (or `gateway peer add`); without
  one the UI reports the real peer-state error. The WireGuard daemon is
  detached by design: closing the UI after Start does not stop it. Use the Stop
  action to stop it and clean its state/handoff key; the real packaged-App
  evidence records Start, Stop and cleanup.
- **SingBox Beta compatibility:** the Desktop app does **not** elevate itself
  and does not bundle sing-box. Starting it as a non-root user fails with an
  actionable message explaining the root requirement and external sing-box
  configuration (`PROXYBOT_SINGBOX_PROGRAM`). This is not a claim that SingBox
  Beta works without root or an external sing-box.

`desktop-v0.0.2-preview.1` was the prior published Preview and builds on both
the bundled Gateway CLI sidecar (MIN-53) and the in-app usage guide (MIN-54),
plus subsequent fixes and the verified `0.0.1` → `0.0.2` upgrade. The release
manifest records its exact tag, commit and artifact hashes. Preview.5 is the
prior `0.0.1` Preview, and
`preview.3` predates the sidecar/guide fixes and should not be used for Gateway
control or first-time usage guidance.

## Download, verify and install

1. Download the `desktop-vX.Y.Z-preview.N` prerelease assets:
   `proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz`, its `.sha256`,
   `release-manifest.json`, `THIRD_PARTY_INVENTORY.json`,
   `THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_NOTICES.md`,
   `THIRD_PARTY_LICENSES.md`, `RELEASE-STATUS.txt` and `licenses/`.
2. Verify the archive with the published sidecar:

   ```bash
   shasum -a 256 -c proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz.sha256
   ```

3. Extract and inspect:

   ```bash
   tar -xzf proxybot-desktop-X.Y.Z-preview-macos-arm64.tar.gz
   cat RELEASE-STATUS.txt
   ```

4. Run `ProxyBot.app` from the extracted folder or move it to `/Applications`.
   Because a browser download is quarantined and this community build is not
   notarized, Finder may block the first launch. After verifying the checksum,
   explicitly clear quarantine from **this app only** and open it:

   ```bash
   xattr -dr com.apple.quarantine /Applications/ProxyBot.app
   open /Applications/ProxyBot.app
   ```

   This does not disable Gatekeeper system-wide. It records your decision to
   run the checksum-verified open-source build; it is not an Apple-trust or
   Gatekeeper-acceptance claim.
5. To remove it, move `ProxyBot.app` to the Trash and remove the Desktop
   profile/data directory you configured. The app's Setup page shows the active
   data directory.

## Build from source (alternative)

```bash
git clone https://github.com/mbpz/proxybot.git
cd proxybot
git checkout <release-commit-or-tag>
cargo build --release --locked \
  --target aarch64-apple-darwin --manifest-path desktop/Cargo.toml
# desktop/target/aarch64-apple-darwin/release/proxybot-desktop-spike
cargo build --release --locked --target aarch64-apple-darwin \
  --manifest-path minimal/Cargo.toml --target-dir desktop/target
# desktop/target/aarch64-apple-darwin/release/proxybot (Gateway CLI sidecar)
```

This requires Rust and the macOS command-line tools. A source build is also
unsigned and not notarized; no Apple credentials are required for the community
Preview build. When packaging, pass the built CLI with
`desktop_release_package.py package --gateway-host-program
desktop/target/aarch64-apple-darwin/release/proxybot`; a development desktop
binary without a sidecar still gives the diagnostic not-configured error. See
`desktop/README.md` for source/test commands.

## License and notice preservation

The community release does not rewrite `rune-a11y@0.0.1` as traceable and does
not invent an SPDX expression or legal conclusion. It remains **UNKNOWN** with
its audit evidence under `docs/status/evidence/min38/d6i/`. The
owner-approved, hash-fixed policy
`.github/scripts/desktop_community_release_policy.json` allows this one UNKNOWN
for the unsigned community Preview only when the bundle includes and verifies:

- AccessKit `LICENSE-MIT`, `LICENSE-APACHE`, `LICENSE.chromium` (pinned
  `f3026222…` / `6d0a5fe…` provenance);
- kurbo `0.8.3` `LICENSE-MIT`, `LICENSE-APACHE`;
- `RUNE-A11Y-THIRD_PARTY_NOTICES.md` plus the Rune root license/third-party
  notice and pinned font/SVG copies;
- registry license/notice texts, `THIRD_PARTY_NOTICES.md`,
  `THIRD_PARTY_LICENSES.md`, `THIRD_PARTY_INVENTORY.json` and
  `THIRD_PARTY_SBOM.cdx.json`.

The Preview workflow runs `desktop_release_inventory.py --require-clear
--community-release-policy .github/scripts/desktop_community_release_policy.json`
and `desktop_community_release_policy.py verify-artifact` on the packaged
archive. Strict/commercial invocation (`--require-clear` with no community
policy) still fails closed while `rune-a11y` is UNKNOWN; the D6-K stable signing
dry-run and stable fail-closed boundary are unchanged. This is an engineering
notice bundle, not legal advice or legal clearance.

## Known limits / not claimed

- **Unsigned/not notarized:** no Developer ID signature, hardened-runtime
  notarization, stapler, Gatekeeper acceptance or Apple trust claim.
- **Not App Store:** no App Store submission or approval is claimed.
- **Not stable/GA:** no stable tag, stable artifact or GA claim; stable remains
  fail-closed and only the optional D6-K signed dry-run exists.
- **Windows x64:** compile-only boundary, no Windows Preview artifact.
- **Gateway privileges/external program:** no root/TUN/pf/sing-box installation
  or self-elevation is performed; SingBox Beta requires root and external
  sing-box. WireGuard RC start/stop is verified with the bundled sidecar, not
  with a bundled sing-box or privileged root flow.
- **Other product/device gates:** physical-device, Gateway/root and other
  external validation remain separate; this document does not claim they are
  complete.
