# ProxyBot 2.3.1 / Desktop 0.0.2 Preview 3 release record

**Status: PUBLISHED on 2027-01-01.** Both GitHub Actions tag workflows
completed successfully and the downloaded installation archives were verified.

| Product | Tag and peeled commit | Published GitHub Release |
| --- | --- | --- |
| Lite CLI 2.3.1 | `minimal-v2.3.1` → `8b198bfe64dd522fab857a9bf60aa1d65d67a693` | [`ProxyBot CLI v2.3.1`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1), non-draft/non-prerelease, published 2027-01-01T09:38:38Z |
| Desktop 0.0.2 Preview 3 | `desktop-v0.0.2-preview.3` → `8b198bfe64dd522fab857a9bf60aa1d65d67a693` | [`ProxyBot Desktop v0.0.2 Preview (UNSIGNED, NOT NOTARIZED)`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3), unsigned prerelease, published 2027-01-01T09:44:47Z |

Both annotated tags point at the same final `main` commit. The Desktop package
bundles the same-commit Lite 2.3.1 Gateway sidecar.

## Workflow evidence

- **Lite:** [Minimal CLI release run 53118834055](https://github.com/mbpz/proxybot/actions/runs/53118834055)
  passed tag/version validation, supply-chain checks, macOS arm64, macOS x64,
  Windows x64 and publishing.
- **Desktop:** [Desktop Preview release run 53118833962](https://github.com/mbpz/proxybot/actions/runs/53118833962)
  passed tag/version validation, license/SBOM policy, macOS arm64 packaging,
  preview verification and publishing. Windows x64 remained a compile-only
  boundary and produced no Desktop artifact.
- Pre-tag release PR #121 passed all 9 CI checks on `a0d10c5` before the release
  PR was merged as `8b198bf`. Local checks also passed: Minimal tests 68,
  release-asset/workflow assertions, Desktop release contract 36 checks, Lite
  Web UI 15 checks and annotated-tag validation 11 checks.

## Public download boundary

The public GitHub Releases intentionally contain installation archives only.
Checksum sidecars, release-hosted installer scripts, provenance manifests,
SBOMs, license reports, signing reports and compile-boundary records remain CI
verification inputs rather than user downloads.

### Lite: exactly three packages

| Asset | Bytes | SHA-256 |
| --- | ---: | --- |
| `proxybot-min-aarch64-apple-darwin.tar.gz` | 5,349,347 | `ca6bff051ccda52872c6f3d40e32c16904b2b6f9cc23dbfc16858ab1ba782592` |
| `proxybot-min-x86_64-apple-darwin.tar.gz` | 5,805,477 | `ee8048619a5373f1eeef3b3204cd82255a71bcbd65d46549fa705b67cd7a1411` |
| `proxybot-min-x86_64-pc-windows-msvc.zip` | 4,846,645 | `14472144bbc707034ce027b26db544c84a981ec321db301368c09a6953db4116` |

All three downloaded files matched the GitHub Release API SHA-256 digests. The
downloaded macOS arm64 archive was extracted without modification and its
binary reported `proxybot 2.3.1`.

### Desktop: exactly one package

| Asset | Bytes | SHA-256 |
| --- | ---: | --- |
| `proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz` | 29,527,724 | `731d3cff001e81586ef1a325db6d743049eca8a4c70e9baefd60d522c7400c78` |

The downloaded archive matched the GitHub Release API digest. After temporary
extraction, `ProxyBot.app` reported bundle version `0.0.2`, and the bundled
`Contents/Resources/bin/proxybot` sidecar reported `proxybot 2.3.1`.

## Product scope

This patch keeps the 2.3.0 capture, Gateway and WireGuard behavior and changes
beginner onboarding:

- Desktop's in-app guide opens with five live-state HTTP-proxy steps. Gateway
  is conditional and WireGuard or internal diagnostics remain in advanced
  product pages.
- Lite Setup opens with a Chinese five-step HTTP-proxy quick start. Existing
  Gateway, WireGuard and doctor content is collapsed under advanced setup.
- The Chinese quick-start guide and beginner manual match the in-app flows.

Both releases remain unsigned open-source community builds outside the App
Store. No Developer ID signing, notarization, stapling, Gatekeeper acceptance
or physical-device acceptance is claimed. Hosted CI and downloaded-asset checks
do not replace physical-device testing.
