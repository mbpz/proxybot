# ProxyBot 2.3.1 / Desktop 0.0.2 Preview 3 release record

**Status at preparation:** source version, release notes and publication entry
points are prepared. Publication occurs only after the final commit passes
hosted CI and the annotated tags are pushed.

| Product | Tag | Expected GitHub Release |
| --- | --- | --- |
| Lite CLI 2.3.1 | `minimal-v2.3.1` | `ProxyBot CLI v2.3.1`, unsigned open-source community release; macOS arm64/x64 and Windows x64 |
| Desktop 0.0.2 Preview 3 | `desktop-v0.0.2-preview.3` | `ProxyBot Desktop v0.0.2 Preview 3 (UNSIGNED, NOT NOTARIZED)`; macOS arm64 prerelease bundling the same-commit Lite 2.3.1 Gateway sidecar |

Both annotated tags must point at the same final commit on `main`.

## Public download boundary

- Lite publishes only `proxybot-min-aarch64-apple-darwin.tar.gz`,
  `proxybot-min-x86_64-apple-darwin.tar.gz` and
  `proxybot-min-x86_64-pc-windows-msvc.zip`.
- Desktop publishes only `proxybot-desktop-*-preview-*.tar.gz`.
- Checksums, installer scripts, provenance manifests, SBOM, license reports,
  signing reports and compile-boundary records remain CI verification inputs and
  are not attached to the public GitHub Release.

This patch keeps the 2.3.0 capture, Gateway and WireGuard behavior and changes
the beginner-facing product flows:

- Desktop's in-app guide opens with five live-state HTTP-proxy steps. Gateway
  is conditional and WireGuard or internal diagnostics remain in advanced
  product pages.
- Lite Setup opens with a Chinese five-step HTTP-proxy quick start. Existing
  Gateway, WireGuard and doctor content is collapsed under advanced setup.
- The Chinese quick-start guide and beginner manual match the in-app flows.

## Publication evidence

To be completed only from the successful tag workflows and downloaded assets:

- final commit and annotated tag peeled commits;
- Minimal CLI release run and Desktop Preview release run URLs;
- published asset list, sizes and SHA-256 verification;
- confirmation of unsigned community status and absence of signing/notarization
  claims.

No physical-device acceptance is inferred from hosted CI.
