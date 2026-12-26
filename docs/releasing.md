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
no release, tag, or push step.

## Release

1. Bump `minimal/Cargo.toml` (and the `proxybot-min` lock entry).
2. Update `minimal/CHANGELOG.md`, release notes, and `docs/release-checklist.md`.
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
6. Wait for tag/version validation, both macOS builds, the Windows build, and
   publishing to succeed.
7. Verify the downloaded asset checksum and run the smoke test against the
   GitHub asset:
   ```bash
   gh release download minimal-v2.1.2 -D /tmp/release
   cd /tmp/release
   shasum -a 256 -c proxybot-min-aarch64-apple-darwin.tar.gz.sha256
   ```
8. Record the tag commit SHA, run URLs, published asset SHA-256 values, and the
   platform evidence level in `docs/status/` and update `docs/status.md`,
   `docs/release-checklist.md` and `HANDOFF.md` only for evidence actually
   obtained. Do not record device acceptance from CI alone, and never mark
   physical-device, Intel/phone, root-isolated Gateway or signing gates as
   passed when they were not executed.

## Signing and distribution

Current workflow output is checksum-verified only: macOS assets are **unsigned
and not notarized** (no Developer ID/notarization step or credentials in the
workflow), and sing-box is not bundled or modified (operator-supplied GPL-3.0).
Do not describe releases as signed/notarized. Before external or commercial
distribution, complete the gates in `docs/release-checklist.md` and
`docs/legal/sing-box.md` (ADR-0014): Developer ID signing with hardened runtime,
notarization/verification, clean external Gatekeeper test and qualified
licensing review. sing-box version/revision is documented as a validation
baseline, not enforced by runtime code.

## Assets

- `proxybot-min-aarch64-apple-darwin.tar.gz` + `.sha256`
- `proxybot-min-x86_64-apple-darwin.tar.gz` + `.sha256`
- `proxybot-min-x86_64-pc-windows-msvc.zip` + `.sha256`
- `install.sh`, `install.sh.sha256`
- `uninstall.sh`, `uninstall.sh.sha256`

Archives contain `proxybot`, `LICENSE`, `THIRD_PARTY.md`, `uninstall.sh`; they
must not contain sing-box.
The Windows ZIP contains `proxybot.exe`, `LICENSE`, and `THIRD_PARTY.md`.

## CI

`.github/workflows/minimal-ci.yml` runs macOS and Windows tests, the cURL
real-shell tests, the release-tag validator tests, builds both package formats,
and checks their manifests. `.github/workflows/pages.yml` publishes this
documentation.
