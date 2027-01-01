# Releasing ProxyBot CLI

> **Current published release:** `minimal-v2.3.1` was published on
> 2027-01-01T09:38:38Z by run `53118834055`; Desktop Preview 3 uses
> `desktop-v0.0.2-preview.3` at the same final commit and was published by run
> `53118833962`. Public Releases contain only installation archives. The 2.3.0
> commands and evidence below remain as the previous published example.

The minimal CLI is released only by `minimal-release.yml` when a
`minimal-vX.Y.Z` tag is pushed. There is no manual publish dispatch. A manual
`workflow_dispatch` entry exists only in `minimal-trial-build.yml`, which
builds workflow artifacts without any tag, release, or write permission.

## Version

`minimal/Cargo.toml` is the single CLI version source. Keep
`minimal/Cargo.lock` (`proxybot-min`) and `minimal/CHANGELOG.md` in sync. The
annotated tag `minimal-v<version>` must point at a commit whose Cargo.toml and
Cargo.lock carry that same version. **Current source and latest published version is 2.3.1**
(`minimal-v2.3.1` published 2027-01-01T09:38:38Z by run `53118834055`). The previous published version is 2.3.0 (`minimal-v2.3.0`
published 2027-01-01T06:58:33Z as an unsigned community release; tag
`minimal-v2.3.0`).

Existing release tags and releases are immutable history. In particular, do not
move, delete, or rewrite `minimal-v2.0.0`, `minimal-v2.1.0`, **`minimal-v2.1.1`**
(tag commit `5eba36e`; release run `51890630390`), `minimal-v2.2.0`, or the published
**`minimal-v2.3.0`** (published 2027-01-01T06:58:33Z; run `53102427040`).
The earlier 2.0.1 candidate was never published and is superseded by 2.1.1; do
not create a `minimal-v2.0.1` tag. The pushed `minimal-v2.1.0` tag is preserved
and must not be moved or deleted; its release run `51887485377` failed in the
arm64 `macos-14` build before runner allocation, so it has no GitHub Release
and is superseded by 2.1.1. For the published **2.3.0** release, the
annotated tag `minimal-v2.3.0` points at the final CI-tested version commit; do
not reuse 2.1.1 or move any existing tag. For any future release, create a new
annotated tag `minimal-v<version>`; never rewrite existing tags.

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
no release, tag, or push step. Trial artifacts are **unsigned community**
workflow artifacts, not a published Release; under the owner's open-source
community policy (ADR-0020) the tag-push release workflow is also unsigned and
does not require or claim Apple Developer ID signing/notarization/Gatekeeper.

## Release

1. Bump `minimal/Cargo.toml` (and the `proxybot-min` lock entry).
2. Update `minimal/CHANGELOG.md` (`[2.3.0]` section), `minimal/README.md`,
   `docs/gateway-release-notes.md` (unsigned community 2.3.0 release notes and
   required manifest/signing/license content), and `docs/release-checklist.md`.
3. Commit and push `main`; wait for Minimal CLI CI to pass on that commit.
4. Create an annotated tag at the tested commit and push only that tag:
   ```bash
   git tag -a minimal-v2.3.0 -m "ProxyBot CLI 2.3.0 (unsigned community)"
   git push origin minimal-v2.3.0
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
6. Wait for tag/version validation, supply-chain/license inventory, both macOS
   unsigned community builds (including the unsigned status report), the
   Windows build, release-manifest generation and publishing to succeed. No
   Apple credentials/secrets are used. Do not describe unsigned community
   artifacts as Apple-signed, Developer ID signed, notarized, stapled or
   Gatekeeper-verified.
7. Verify the downloaded asset checksums and `release-manifest.json`, and run
   the smoke test against the GitHub asset:
   ```bash
   gh release download minimal-v2.3.0 -D /tmp/release
   cd /tmp/release
   shasum -a 256 -c proxybot-min-aarch64-apple-darwin.tar.gz.sha256
   ```
8. Record the tag commit SHA, run URLs, published asset SHA-256 values,
   unsigned-community status reports (no Apple signing claims) and the platform
   evidence level in `docs/status/` and update `docs/status.md`,
   `docs/release-checklist.md` and `HANDOFF.md` only for evidence actually
   obtained. Do not record device acceptance from CI alone, and never mark
   physical-device, Intel/phone or root-isolated Gateway gates as passed when
   they were not executed. Do not claim Gatekeeper/signing readiness for
   unsigned artifacts; Gatekeeper may warn/block depending on download path and
   policy.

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

## Signing and distribution (open-source community, ADR-0020)

**Current policy: unsigned open-source community release; no Apple signing
blocker.** ProxyBot is distributed as an open-source community edition outside
the Apple App Store. `minimal-release.yml` performs **no Developer ID
Application signing, no ad-hoc signing step, no notarization, no stapling and
no Gatekeeper verification**, and references no Apple credentials or secrets.
Each macOS build writes `signing-report-<target>.json` with
`distribution=open-source-community`, `signing=unsigned-community`,
`developerIdSigned=false`, `notarized=false`, `stapled=false`,
`gatekeeperVerified=false`, `status=unsigned-community-not-notarized`. The
manifest requires those reports and rejects forged signed/notarized claims.

- **Truthful unsigned status:** published 2.0.0/2.1.1/2.2.0/2.3.0
  community artifacts are **unsigned / not Developer ID signed / not notarized**. On arm64
  macOS the Rust linker may embed an ad-hoc linker signature
  (`adhoc,linker-signed`); this is a toolchain artifact, not Apple signing, not
  notarization and not Gatekeeper acceptance. Never describe an unsigned
  community build as signed, notarized, stapled or Gatekeeper-verified.
- **Gatekeeper:** raw CLI tarballs are not staplable (.app/.dmg/.pkg). Gatekeeper
  may warn or block depending on download path/quarantine/host policy; no
  clean-external-Mac Gatekeeper acceptance is claimed and do not instruct users
  to disable Gatekeeper.
- **Optional legacy signing helpers:** `.github/scripts/macos-signing-preflight.sh`
  and `.github/scripts/macos-sign-and-notarize.sh` remain in the repository as
  optional tooling/history for a future explicit signed-distribution decision;
  they are **not used by the release workflow**, not required, and no signed
  artifact/receipt is claimed. (Apple notary acceptance of a raw Mach-O CLI zip
  was never verified.)
- **GPL-3.0 boundary unchanged:** sing-box remains external, unmodified,
  operator-supplied GPL-3.0 and is never bundled, linked or redistributed;
  archives/manifest reject any sing-box/GPL entry. Sing-box version/revision is
  a documented validation baseline, not enforced by runtime code.
- **Legal boundary:** the deterministic inventory/SBOM/license bundle and its
  six `UNKNOWN` license-text crates are an engineering notice artifact, not
  legal advice or completed legal clearance; qualified review is recommended
  before bundling/modifying/commercial distribution (ADR-0014/ADR-0020).

## Assets

- `proxybot-min-aarch64-apple-darwin.tar.gz` + `.sha256`
- `proxybot-min-x86_64-apple-darwin.tar.gz` + `.sha256`
- `proxybot-min-x86_64-pc-windows-msvc.zip` + `.sha256`
- `install.sh`, `install.sh.sha256`
- `uninstall.sh`, `uninstall.sh.sha256`
- `release-manifest.json` (published by the publish job after verifying
  checksums/archives/unsigned-community status reports; records source
  tag/version/commit, distribution/signing policy and every artifact SHA-256)
- `signing-report-aarch64-apple-darwin.json`,
  `signing-report-x86_64-apple-darwin.json` (unsigned-community status reports:
  no Developer ID/notarization/Gatekeeper claim; required by the manifest)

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
