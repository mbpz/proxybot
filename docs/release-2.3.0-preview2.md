# ProxyBot Lite 2.3.0 and Desktop Preview 2 release

Published: 2027-01-01. Both release channels were built and published by
GitHub Actions from annotated tags on the same final commit
`b2e2b32e5c995b45b88d2e93606af96cfc68c04b`. No local release build or packaging
was used.

## Published releases

| Channel | Tag / commit | GitHub Release | Workflow |
| --- | --- | --- | --- |
| Lite CLI 2.3.0 | `minimal-v2.3.0` → `b2e2b32` | `ProxyBot CLI v2.3.0`, published 2027-01-01T06:58:33Z, non-draft/non-prerelease, 13 assets | [53102427040](https://github.com/mbpz/proxybot/actions/runs/53102427040) success |
| Desktop 0.0.2 Preview 2 | `desktop-v0.0.2-preview.2` → `b2e2b32` | `ProxyBot Desktop v0.0.2 Preview (UNSIGNED, NOT NOTARIZED)`, published 2027-01-01T07:01:35Z, unsigned prerelease | [53102427158](https://github.com/mbpz/proxybot/actions/runs/53102427158) success |

PR #117 passed macOS/Windows Minimal CI, supply-chain checks and package gates
before tagging. Both annotated tags were resolved locally and then rechecked by
the release workflows against their validated commit before publication.

## Lite 2.3.0 assets

The downloaded GitHub Release assets matched their published `.sha256`
sidecars and the GitHub API digests:

| Asset | SHA-256 |
| --- | --- |
| `proxybot-min-aarch64-apple-darwin.tar.gz` | `97094abf51778f93f10dddc694b06bf80794320d2c18da395d0a1c220ec7081f` |
| `proxybot-min-x86_64-apple-darwin.tar.gz` | `addc6dd971b1d5f8637fbf73a26463fa5839ff01be693863246f4f11db17c914` |
| `proxybot-min-x86_64-pc-windows-msvc.zip` | `f986564fd9450c919e129023e05586a313c0dd41ff61038dea4972a7ff7801df` |

The release also contains `.sha256` sidecars, `install.sh`/`uninstall.sh` and
their checksums, `release-manifest.json`, and unsigned-community signing
reports for both macOS targets. The manifest records tag `minimal-v2.3.0`,
version `2.3.0` and the full commit above. macOS reports explicitly state
`developerIdSigned=false`, `notarized=false`, `gatekeeperVerified=false` and
`status=unsigned-community-not-notarized`; Windows has no Authenticode claim.

This release includes the M1 full-device coverage foundations (per-class TUN
and native-WireGuard L3/L4 observation, payload-free flow evidence, bounded
aggregation and IPv4/IPv6 forwarding proofs), shared Lite/Desktop profile
inputs, Gateway reliability fixes, and the Rust WireGuard Gateway RC opt-in.
Conditional HTTP(S)/WSS cleartext still requires user-CA trust and no pinning;
UDP/QUIC/DNS are not decrypted. Physical Windows/Intel lanes remain canceled,
and unexecuted real-phone IPv6/per-class cells remain explicit boundaries
documented by the M1 convergence report.

## Desktop Preview 2 asset

GitHub Release `desktop-v0.0.2-preview.2` contains:

- `proxybot-desktop-0.0.2-preview-macos-arm64.tar.gz`, 29,536,248 bytes,
  SHA-256 `673a0ac1849d4ac950b010ff20a49c043dd887474ff448ca2b8d4830a070f69c`;
- its `.sha256` sidecar;
- `release-manifest.json`, `RELEASE-STATUS.txt`, license inventory/SBOM/notices,
  the license text bundle and `windows-status.txt`.

The tag resolves to `b2e2b32`; `desktop/Cargo.toml` and `desktop/Cargo.lock`
remain version `0.0.2`, and the tag supplies Preview number 2. The release
workflow verified the archive/manifest/checksums, unsigned/ad-hoc labels,
community notice policy and bundled arm64 Lite 2.3.0 Gateway sidecar. Windows
x64 was checked only as a compile boundary and produced no Desktop artifact.

Desktop Preview 2 is an unsigned open-source community prerelease, not a
signed/notarized/stable/GA build. The Desktop stable workflow remains
credential-gated and fail-closed; no stable Desktop Release was created.

## Final FULLTEST state

The 2.3.0 preparation commit includes the owner-attested T14 final recovery
gate result: UID 0, exit 0, 12/12 checks PASS and `BLOCKERS=0`. Linear MIN-85
and parent MIN-71 are Done; the Mini team has no active issue. Exact sanitized
evidence is archived at `docs/status/2027-01-01-t14-final-signoff.md` in the
repository.
