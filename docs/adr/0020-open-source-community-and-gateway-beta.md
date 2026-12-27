# ADR-0020: Open-source community distribution, unsigned macOS artifacts, and Gateway Beta/RC decision

- **Status:** Accepted (product-owner decision, 2026-12-27; implementation independently reviewed and merged into `main` at `d025336`)
- **Date:** 2026-12-27
- **Issues:** MIN-23, MIN-24, MIN-26, MIN-15 (Gateway open-source closure)
- **Related:** ADR-0010 (Gateway Beta boundary), ADR-0012 (minimal release),
  ADR-0014 (distribution/GPL/signing boundaries), ADR-0019 (Rune desktop shell)
- **Supersedes:** the Apple Developer ID/notarization/Gatekeeper requirement and
  "future tag release gated on Apple credentials" portion of ADR-0014 for the
  open-source community CLI. ADR-0014's GPL-3.0 sing-box boundary and
  "not legal advice" boundary remain in force.

## Context

ProxyBot is an open-source (MIT) project. The project owner has decided that the
current distribution is a downloadable, installable, usable **open-source
community edition** delivered outside the Apple App Store; an App Store listing
is not planned.

MIN-23 had added a macOS Developer ID/hardened-runtime/notarization/stapling/
Gatekeeper release gate with Apple credentials from CI secrets. In this
environment those credentials are absent, so the tag release workflow was
`BLOCKED` at preflight and could not publish the Rust WireGuard-first Gateway.
That gate is incompatible with the owner's open-source community distribution
decision: Apple credentials, Developer ID signing, notarization, stapling and
Gatekeeper acceptance are no longer release blockers, and no such completion
may be claimed falsely.

The Rust WireGuard Gateway has extensive automated/local evidence (MIN-16–22,
25, 29, 40–42) but the physical iPhone + Android + desktop WireGuard matrix
(MIN-24) was never executed because no authorized devices were available.
MIN-26 (the WireGuard default switch / GA decision) therefore needs an explicit
product decision rather than a silent default flip or an invented physical
acceptance claim. MIN-15 (Gateway Release umbrella) must not remain an open
parent that silently requires a future GA/default switch.

## Decision

1. **Open-source community distribution and truthful unsigned status.**
   - ProxyBot community releases are distributed from GitHub
     releases/source archives, not the App Store.
   - macOS community artifacts are **unsigned community artifacts**: the release
     workflow performs **no Developer ID Application signing, no notarization,
     no stapling and no Gatekeeper verification**, and references no Apple
     credentials/secrets. Reports and documentation must label them
     `unsigned-community-not-notarized` / `Developer ID unsigned` / `not
     notarized`; they must never be described as Apple-signed, Developer ID
     signed, notarized, stapled or Gatekeeper-verified.
   - On arm64 macOS the Rust linker may emit an ad-hoc **linker signature**
     (`adhoc,linker-signed`). This is a toolchain artifact, not Apple signing,
     not notarization and not a Gatekeeper acceptance; documentation must not
     present it as a signing claim. The release workflow does not run an ad-hoc
     signing step.
   - Users may see Gatekeeper/quarantine warnings depending on download path and
     host policy; documentation must not promise frictionless Gatekeeper
     acceptance and must not instruct users to disable Gatekeeper. Existing
     published 2.0.0/2.1.1 assets remain unsigned historical artifacts.
   - The `minimal-release.yml` workflow and release manifest reflect this
     policy: unsigned-community status reports are required for macOS targets,
     forged signed/notarized claims are rejected, checksums/source tag/commit/
     license/SBOM/notice/Sing-box-absence checks remain enforced, and the
     existing tag-only publication/permissions remain unchanged.
2. **GPL-3.0 sing-box boundary unchanged.**
   - ProxyBot does not bundle, link, modify or redistribute sing-box. SingBox
     Beta compatibility remains an operator-supplied, separate GPL-3.0 process;
     release archives/manifest reject any sing-box/GPL entry.
   - Qualified legal review of GPL/sing-box obligations and the six
     license-text `UNKNOWN` crates is not performed or claimed by this ADR or
     the engineering inventory; the generated inventory/SBOM/license bundle is
     an engineering artifact, not legal advice or legal clearance.
3. **MIN-26 decision: Gateway stays Beta + WireGuard RC opt-in + fallback.**
   - Gateway remains **Beta**, not GA.
   - The Rust-native WireGuard path remains **Release Candidate, opt-in**,
     selected explicitly with `proxybot gateway start --transport wireguard`.
   - The legacy default `proxybot gateway start` remains **SingBox Beta
     compatibility** (because physical-device evidence is incomplete and no GA
     default switch is justified).
   - The supported fallback/rollback is explicit
     `proxybot gateway start --transport singbox` with the operator-supplied
     sing-box; switching preserves WireGuard peers, device registry, legacy
     Gateway state and SQLite history. No default switch, GA tag or stable
     Gateway Release is made by this decision.
   - Revisiting a GA/default switch requires a new owner decision plus complete
     physical iPhone/Android/desktop WireGuard evidence and the remaining
     hardening/legal gates; absence of that evidence is not a release failure
     to be hidden.
4. **MIN-24 physical matrix boundary: retained, non-blocking for community Preview.**
   - The existing MIN-24 automated/local/hosted evidence and its explicit
     uncovered physical matrix remain recorded; no physical-device acceptance
     is claimed.
   - Because open-source community Preview does not require a GA Gateway
     release, MIN-24 physical acceptance is recommended to be marked
     **Canceled / non-blocking** for the community Preview by the supervisor
     (not Done as physical acceptance); its evidence is retained and any future
     GA claim must re-open/complete the physical matrix.
5. **MIN-23 / MIN-15 closure.**
   - With Apple signing removed as a blocker, the MIN-23 engineering release
     pipeline (checksummed archives, inventory/SBOM/notice bundle, unsigned
     community workflow/manifest, no bundled GPL sing-box, tests/evidence) is
     sufficient for open-source community delivery; MIN-23 is recommended
     **Done** (with the six license-text UNKNOWNs and not-legal-advice boundary
     disclosed).
   - MIN-26 is completed by this explicit Beta/RC/fallback decision; MIN-15's
     former "must switch to GA" parent expectation is retired. The supervisor
     should clean up/close MIN-15 (Done for community-release closure or
     Canceled as the retired GA-umbrella tracking issue), not leave an open
     parent that requires a future GA switch.

## Consequences

- Open-source users can download/install the published unsigned community CLI
  for the explicit HTTP-proxy workflows and can build/install the current
  unsigned community binary from source (including the Rust WireGuard Gateway
  RC opt-in). Source version **2.2.0** is prepared for the upcoming
  `minimal-v2.2.0` unsigned community release, which includes the Rust
  WireGuard Gateway RC. A **new published Gateway release is still a separate
  owner/CI action**; the existing 2.1.1 tag predates the new Rust WireGuard
  Gateway code and remains unchanged.
- Apple-signed/notarized/Gatekeeper-verified claims are removed from release
  requirements and documentation; unsigned/Gatekeeper limitations remain
  visible.
- Gateway physical-device coverage gaps remain recorded; Beta/RC statements
  remain truthful; no GA/default-switch claim is made.
- GPL-3.0 sing-box remains external; qualified legal review is still not
  claimed.

## Evidence

- `docs/status/2026-12-27-gateway-opensource-closure.md` (audit, rerun results,
  exact community steps, recommended Linear states)
- `docs/status/evidence/gateway-opensource-closure/` (`MANIFEST.sha256`)
- `.github/workflows/minimal-release.yml`,
  `.github/scripts/generate-release-manifest.py`,
  `.github/scripts/test-release-assets-and-signing.sh`
- `docs/gateway-beta.md`, `docs/gateway-compatibility-migration.md`,
  `docs/gateway-release-notes.md`, `docs/release-checklist.md`,
  `docs/releasing.md`, `minimal/README.md`, READMEs and status docs
- `docs/status/2026-12-27-min23-gw-r8-release-license.md`,
  `docs/status/2026-12-27-min24-gw-r9-acceptance-matrix.md`,
  `docs/status/2026-12-27-min29-gw-r12-singbox-compat.md`,
  `docs/legal/gateway-dependency-audit.md`, `docs/legal/sing-box.md`
