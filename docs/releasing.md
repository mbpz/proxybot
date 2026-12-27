# Releasing ProxyBot CLI

The minimal CLI is released only by `minimal-release.yml` when a
`minimal-vX.Y.Z` tag is pushed. There is no manual publish dispatch. A manual
`workflow_dispatch` entry exists only in `minimal-trial-build.yml`, which
builds workflow artifacts without any tag, release, or write permission.

## Version

`minimal/Cargo.toml` is the single CLI version source. Keep
`minimal/Cargo.lock` (`proxybot-min`) and `minimal/CHANGELOG.md` in sync. The
annotated tag `minimal-v<version>` must point at a commit whose Cargo.toml and
Cargo.lock carry that same version.

Existing release tags and releases are immutable history. In particular, do not
move, delete, or rewrite `minimal-v2.0.0`, `minimal-v2.1.0`, or the currently
published **`minimal-v2.1.1`** (tag commit `5eba36e`; release run `51890630390`).
The earlier 2.0.1 candidate was never published and is superseded by 2.1.1; do
not create a `minimal-v2.0.1` tag. The pushed `minimal-v2.1.0` tag is preserved
and must not be moved or deleted; its release run `51887485377` failed in the
arm64 `macos-14` build before runner allocation, so it has no GitHub Release
and is superseded by 2.1.1. For a future release, use a new version and
annotated tag at the final CI-tested version commit.

```bash
# after editing Cargo.toml
cargo test --locked --manifest-path minimal/Cargo.toml
sh minimal/package.sh
sh minimal/rc-smoke-test.sh
bash .github/scripts/test-validate-release-tag.sh
```

## Trial build (never publishes)

Before creating a release tag, use the **Minimal CLI trial build (no publish)**
workflow with a branch/tag/commit ref. It resolves that ref to one commit,
verifies Cargo.toml/Cargo.lock, builds macOS arm64/x64 and Windows x64, and
uploads only workflow artifacts. Its permissions are `contents: read`; it has
no release, tag, or push step. Trial artifacts are **unsigned** and are not a
signed/notarized Gateway Release; the release signing gate below applies only
to the tag-push release workflow.

## Release

1. Bump `minimal/Cargo.toml` (and the `proxybot-min` lock entry).
2. Update `minimal/CHANGELOG.md`, release notes (see
   `docs/gateway-release-notes.md` for the unpublished Gateway Release draft and
   required manifest/signing/license content), and `docs/release-checklist.md`.
3. Commit and push `main`; wait for Minimal CLI CI to pass on that commit.
4. Create an annotated tag at the tested commit and push only that tag:
   ```bash
   git tag -a minimal-v2.1.2 -m "ProxyBot CLI 2.1.2"
   git push origin minimal-v2.1.2
   ```
   The tag push is the sole publishing entry point for
   `minimal-release.yml`.
5. The validate job runs `.github/scripts/validate-release-tag.sh`: it resolves
   `refs/tags/<tag>^{commit}`, rejects a missing/malformed tag, rejects a
   checked-out commit that differs from the tag commit, and rejects a
   Cargo.toml/Cargo.lock version mismatch before any build starts. All build
   jobs and the publish job check out that exact resolved commit and verify
   `git rev-parse HEAD`; publish re-fetches the tag and refuses to publish if
   the tag no longer points at the validated commit.
6. Wait for tag/version validation, supply-chain/license inventory, macOS
   Developer ID preflight + sign/notarize/verify, both macOS builds, the Windows
   build, release-manifest generation and publishing to succeed. If Apple
   credentials are absent, the macOS build fails at preflight by design and
   nothing is published; do not call an unsigned trial build a signed release.
7. Verify the downloaded asset checksums and `release-manifest.json`, and run
   the smoke test against the GitHub asset:
   ```bash
   gh release download minimal-v2.1.2 -D /tmp/release
   cd /tmp/release
   shasum -a 256 -c proxybot-min-aarch64-apple-darwin.tar.gz.sha256
   ```
8. Record the tag commit SHA, run URLs, published asset SHA-256 values, signing
   report/notary/Gatekeeper evidence (only if actually obtained) and the
   platform evidence level in `docs/status/` and update `docs/status.md`,
   `docs/release-checklist.md` and `HANDOFF.md` only for evidence actually
   obtained. Do not record device acceptance from CI alone, and never mark
   physical-device, Intel/phone, root-isolated Gateway or signing gates as
   passed when they were not executed. A signed/notarized macOS tag release
   additionally requires clean external-Mac Gatekeeper install/launch evidence
   before claiming it is Gatekeeper-ready.

## Gateway Release licensing and provenance assets

Before the release tag:

```bash
python3 minimal/tools/generate_license_inventory.py
python3 minimal/tools/generate_license_inventory.py --check
bash .github/scripts/test-release-assets-and-signing.sh
```

This keeps `minimal/THIRD_PARTY_INVENTORY.json`,
`minimal/THIRD_PARTY_SBOM.cdx.json` and `minimal/THIRD_PARTY_LICENSES.md`
deterministic and in sync with `minimal/Cargo.lock`/`deny.toml`. Archives
include those files plus `LICENSE`, `THIRD_PARTY.md` and `uninstall.sh`; the
release workflow refuses any archive entry matching sing-box/GPL and the
publish job generates `release-manifest.json` (source tag/version/commit,
artifact checksums, license/SBOM hashes and signing reports). Historical tags
and releases (including `minimal-v2.1.1`) are immutable; do not rewrite them.

## Signing and distribution

**Current status: BLOCKED for signed tag releases.** The tag-push
`minimal-release.yml` now requires macOS Developer ID Application signing,
hardened runtime, notarization and verification before a macOS build can
succeed. Credentials are read only from CI secrets and never printed:
`MACOS_DEVELOPER_ID_P12_BASE64`, `MACOS_DEVELOPER_ID_P12_PASSWORD`,
`MACOS_KEYCHAIN_PASSWORD`, optional `MACOS_SIGNING_IDENTITY`,
`APPLE_NOTARY_KEY_ID`, `APPLE_NOTARY_ISSUER_ID`,
`APPLE_NOTARY_KEY_P8_BASE64`. The preflight is
`.github/scripts/macos-signing-preflight.sh --require`; signing/notarization is
`.github/scripts/macos-sign-and-notarize.sh` (`codesign --options runtime
--timestamp`, `notarytool ... --wait`, `spctl --assess --type execute`). A raw
Mach-O CLI tarball has no staplable app/dmg/pkg bundle; the signing report
records `stapling: not_applicable_raw_binary`. Acceptance of a bare Mach-O CLI
zip by Apple's notary service is unverified without credentials (the local
fake-tool test proves command ordering only); if Apple rejects that format, a
future `.pkg`/`.app`/DMG artifact and `stapler validate` path is required.

Secret values are bound only as step-level env on the preflight and sign
steps; the build job has no job-level secret env, so cargo/crate build.rs,
cache, test and package/upload steps do not inherit signing/notary secrets.

No signed/notarized Gateway Release exists yet; published 2.0.0 and 2.1.1
macOS assets remain **unsigned and not notarized** history. A local dry-run
(`bash .github/scripts/macos-signing-preflight.sh --dry-run`) reports
`MACOS_SIGNING_STATUS: BLOCKED` when secrets are absent; the fake-tool test in
`test-release-assets-and-signing.sh` never contacts Apple and is not a real
signature/notarization/Gatekeeper receipt. Do not describe an unsigned preview
as signed/notarized. sing-box remains external, unmodified, operator-supplied
GPL-3.0 and is never bundled; sing-box version/revision is a documented
validation baseline, not enforced by runtime code. Before external or
commercial distribution, complete the gates in `docs/release-checklist.md`
and `docs/legal/sing-box.md` (ADR-0014), including clean external Mac
Gatekeeper validation and qualified licensing review of the `UNKNOWN` notice
texts listed in `docs/legal/gateway-dependency-audit.md`.

## Assets

- `proxybot-min-aarch64-apple-darwin.tar.gz` + `.sha256`
- `proxybot-min-x86_64-apple-darwin.tar.gz` + `.sha256`
- `proxybot-min-x86_64-pc-windows-msvc.zip` + `.sha256`
- `install.sh`, `install.sh.sha256`
- `uninstall.sh`, `uninstall.sh.sha256`
- `release-manifest.json` (published by the publish job after verifying
  checksums/archives/signing reports; records source tag/version/commit and
  every artifact SHA-256)
- `signing-report-aarch64-apple-darwin.json`,
  `signing-report-x86_64-apple-darwin.json` (non-secret codesign/notary/
  Gatekeeper results; required by the manifest)

Archives contain `proxybot`, `LICENSE`, `THIRD_PARTY.md`,
`THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json`,
`THIRD_PARTY_LICENSES.md`, `uninstall.sh`; they must not contain sing-box.
The Windows ZIP contains `proxybot.exe`, `LICENSE`, `THIRD_PARTY.md`, the
inventory/SBOM/license files, and must not contain sing-box. Windows has no
Authenticode signing; the manifest records it as `unsigned`.

## CI

`.github/workflows/minimal-ci.yml` runs macOS and Windows tests, the cURL
real-shell tests, the release-tag validator tests, builds both package formats,
and checks their manifests. `.github/workflows/pages.yml` publishes this
documentation.
