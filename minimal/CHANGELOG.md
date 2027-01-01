# ProxyBot minimal changelog

## [2.3.1] — 2027-01-01

**Unsigned open-source community patch release.** The `minimal-v2.3.1` tag and
GitHub Actions publication use this source entry; the existing
`minimal-v2.3.0` tag and release remain immutable.

### Changed

- **Beginner onboarding:** Lite Setup now opens with a five-step Chinese HTTP
  proxy quick start, live host address, CA QR guidance, verification and
  restore instructions. Gateway is presented only when an app does not honor
  the proxy; existing Gateway, WireGuard and diagnostic details remain under a
  collapsed advanced section.
- **Desktop guide:** the in-app guide now starts with the same five-step
  HTTP-proxy flow using live host state. WireGuard, counters, leases and doctor
  terminology are kept out of the beginner view and remain available in the
  advanced product pages.
- **Documentation and tests:** the Chinese beginner manual and quick start
  match the in-app flows. Desktop unit tests and Lite Web UI regressions cover
  the simplified flow, dynamic addresses and advanced-content separation.

### Notes

- No protocol or capture behavior changed relative to 2.3.0.
- `desktop-v0.0.2-preview.3` is the matching unsigned Desktop prerelease and
  bundles the same-commit Lite 2.3.1 Gateway sidecar.
- macOS community artifacts remain unsigned / not Developer ID signed / not
  notarized. Hosted CI is not physical-device acceptance.

## [2.3.0] — 2027-01-01

**Unsigned open-source community build.** Prepared for the `minimal-v2.3.0`
release tag and GitHub Actions publication; this source entry does not claim
that the tag or GitHub Release already exists.

### Added / Changed

- **M1 full-device coverage foundations for Wi‑Fi-only Gateway:** per-class TUN
  and native WireGuard L3/L4 observation, payload-free flow and capture
  evidence, bounded in-place flow aggregation, Gateway UI projections, and
  root-isolated IPv4/IPv6 forwarding proofs including UDP/53, QUIC policy,
  other UDP and ICMP. Conditional HTTP(S)/WSS cleartext remains limited to
  clients that trust the user CA and do not pin; pinned or untrusted traffic
  remains metadata-only. Real-phone IPv6 and unexecuted per-class device
  matrix cells remain explicit evidence boundaries.
- **Shared Lite/Desktop profile inputs:** the native Desktop Preview and Lite
  can use the same profile, CA, history and rules while retaining profile
  ownership and migration safeguards.
- **Gateway reliability:** PF enable/disable ownership and stale-token recovery
  are preserved, Gateway selects and releases a free TUN, isolated profiles
  receive their own QUIC policy, a failed PF heartbeat terminates the child
  fail-closed, WireGuard handshake rate windows reset correctly, and TUN pcap
  readers stop promptly during shutdown.
- **Onboarding and diagnostics:** Lite and Desktop Wi‑Fi-only guidance is
  aligned, MIUI proxy-cache recovery is documented, and bind/preflight errors
  are reported directly instead of being hidden.
- The dependency/license inventory, SBOM and notice bundle are regenerated for
  the 2.3.0 lock/version. The release remains unsigned / not Developer ID
  signed / not notarized; no external sing-box binary is bundled.

### Notes

- `minimal-v2.2.0` and all earlier published tags/releases remain immutable.
- Physical Windows/Intel hardware lanes and real-phone IPv6 remain outside the
  evidence actually executed; hosted CI and root probes do not replace them.

## [2.2.0] — 2026-12-27

**Unsigned open-source community build; includes the Rust WireGuard Gateway
Release Candidate.** Prepared for the upcoming `minimal-v2.2.0` tag/CI
publication by the supervisor; this source/changelog entry is not a claim that
the tag or GitHub Release already exists. Historical 2.1.1 release notes and
assets remain unchanged.

### Added / Changed (release content)

- **Rust-native WireGuard Gateway Release Candidate, opt-in**
  (`proxybot gateway start --transport wireguard`): no root/TUN/pf/launchd or
  sing-box required; authenticated handoff, WireGuard-confirmed device
  registry, DNS/UDP/QUIC/IPv6 fail-closed policy, `gateway doctor` and Web UI
  gateway panel/status timeline. Physical iPhone/Android/desktop WireGuard
  matrix (MIN-24) is **not complete** and no physical-device acceptance is
  claimed.
- **Gateway remains Beta** (MIN-26 decision / ADR-0020): legacy default
  `gateway start` remains **SingBox Beta compatibility** (root/TUN/pf +
  operator-supplied external GPL-3.0 sing-box, never bundled); WireGuard is
  explicit RC opt-in; explicit `--transport singbox` remains fallback/rollback;
  no GA/default switch/stable Gateway Release is claimed.
- **Unsigned community distribution:** open-source community build outside the
  Apple App Store; macOS artifacts are checksum-verified **unsigned / not
  Developer ID signed / not notarized**; no Apple Developer ID, notarization,
  stapling or Gatekeeper verification is required or claimed. The release
  workflow performs no Developer ID or ad-hoc signing step and requires
  unsigned-community status reports; the release manifest rejects forged
  signed/notarized claims. On arm64 macOS the Rust linker may attach an ad-hoc
  linker signature (`adhoc,linker-signed`), which is not Apple signing.
  Gatekeeper may warn or block depending on download path/policy.
- Explicit HTTP proxy / local Web UI / CA / capture history, rules, HAR export,
  profile lease and the existing platform boundaries remain; no sing-box/GPL
  binary is bundled (release archives/manifest reject such entries).
- Dependency/license inventory/SBOM/notice bundle regenerated for the 2.2.0
  lock/version; six license-text `UNKNOWN` crates remain explicitly disclosed
  (engineering notice bundle, **not legal advice or legal clearance**).
- CLI version is **2.2.0** in `minimal/Cargo.toml` and synchronized in
  `minimal/Cargo.lock`; version-related tests updated accordingly. No Rust
  business logic was changed for this release-preparation commit.

### Notes

- `minimal-v2.1.1` and earlier published tags/releases remain immutable
  history; published 2.1.1 assets predate the Rust WireGuard Gateway code.
- `minimal-v2.2.0` tag creation, CI publication and Linear updates are
  supervisor actions after review; this branch creates no tag/Release.

## [2.1.1] — 2026-12-26

Release-engineering patch; functional behavior is the same as 2.1.0. This is
the actual release candidate after the 2.1.0 tag's release workflow failed to
produce a GitHub Release. See `docs/status/2026-12-26-release-2.1.1.md`.

### Fixed

- macOS arm64 release and trial builds now use the supported `macos-latest`
  runner label instead of `macos-14`, which was cancelled twice before runner
  allocation in the 2.1.0 release run `51887485377`. macOS x64 keeps the tested
  `macos-15-intel` label, Windows keeps `windows-latest`, and tag validation,
  commit binding, build/publish checks and publication permissions are
  unchanged.

### Changed

- CLI version is 2.1.1, sourced from `minimal/Cargo.toml` and synchronized in
  `minimal/Cargo.lock`; the `proxybot update --version` help example uses the
  compiled package version.

### Notes

- The pushed **`minimal-v2.1.0`** tag is preserved and is not moved or deleted.
  Its release run `51887485377` passed validate, Windows x64 and macOS x64 but
  the arm64 build twice received no runner (immediate cancellation, empty
  runner name, no steps), so publish was skipped and **no GitHub Release
  exists for 2.1.0**.
- 2.1.1 supersedes 2.1.0 as the actual release candidate. Latest published
  release remains **2.0.0** until the tag-only 2.1.1 release succeeds.
- Gateway remains macOS Beta, macOS assets are unsigned/unnotarized (ADR-0014),
  and physical Windows/Intel/phone plus root-isolated macOS acceptance remain
  unverified and unchecked.

## [2.1.0] — 2026-12-26 (tag pushed; no Release; superseded by 2.1.1)

2.1 quality work plus the P1 stability batch that was prepared as the
unpublished 2.0.1 candidate. The 2.0.1 candidate was never tagged or published;
its fixes are carried into 2.1.1.

The `minimal-v2.1.0` tag was pushed and is preserved (not moved or deleted), but
release run `51887485377` produced no GitHub Release: validate, Windows x64 and
macOS x64 passed; the arm64 build was cancelled twice before runner allocation
(macos-14, no steps); publish was skipped. 2.1.1 replaces it as the release
candidate. See `docs/status/2026-12-26-release-2.1.0.md` for the historical
failure record.

### Fixed

- Connection metadata for SNI, gateway source and device identity is scoped to
  the proxy connection instead of unbounded process-wide maps. Reused client
  addresses do not inherit previous metadata, and HTTP/80 identity remains
  unknown.
- Live SSE records follow the same filter contract as the request list, and
  pagination uses a stable `(ts, id)` cursor with client dedupe so continuous
  capture does not duplicate, skip, or evict loaded older pages.
- HAR export includes every matching retained record by default instead of the
  200-row list page, streams bounded batches, supports exact-host export, and
  reports scope, totals, row limits, and stored body truncation separately.
- Platform status wording across README, getting-started and status pages now
  distinguishes published releases, hosted CI and physical-device acceptance.
- The TLS dashboard shows the runtime `rules/passthrough.txt` path for the
  active data directory and explains possible TLS failure causes without
  treating `CertificateUnknown` or handshake EOF as proof of pinning.
- **Copy as cURL (`PB-01` / MIN-2):** arguments are serialized one by one with
  safe POSIX `sh`/`zsh` quoting for an explicitly selected shell. URLs, methods,
  headers and bodies with quotes, newlines, `$()`, backticks and backslashes
  round-trip through real shells. NUL, lone surrogates, truncated/unavailable
  or non-UTF-8 bodies, and ProxyBot-decoded bodies are refused instead of
  producing a partial command. `--globoff` and curl's empty-header syntax are
  used. A matching captured `Host` header and its explicit non-default port are
  preserved in the URL/header; mismatched, malformed or multiple `Host` headers
  fail closed with a clear reason. Bare IPv6 destinations are bracketed in the
  URL authority (with and without a captured Host header/port). The copy entry
  is hidden on Windows until a verified PowerShell format exists.
- **Gateway recovery truthfulness (`PB-02` / MIN-3):** `gateway stop`, the
  supervisor, and `gateway uninstall-service` now distinguish process exit,
  launchd cleanup and network recovery. Recovery failures return non-zero,
  persist `recovery_failed` with aggregated `recovery_errors`, and remain
  retryable; only a complete cleanup marks `stopped`. Remaining cleanup steps
  are still attempted after one fails. Bootout/plist/service-inspection failures
  are no longer swallowed, and stale state is re-read before orphan termination.
  Process ownership reads `ps` with a canonical C/UTC environment so locale and
  timezone cannot change the supervisor start token; a missing identity field
  for a live PID is a retryable verification error, never reported as `Gone`.
- **Release tag binding (`PB-03` / MIN-4):** `minimal-v*` tag push is the only
  publish entry point. Validation, macOS/Windows builds and publication use the
  same resolved and verified annotated-tag commit SHA; publish re-checks the tag
  before releasing. Manual trial builds moved to the separate non-publishing
  `minimal-trial-build.yml` workflow. The historical `minimal-v2.0.0` tag and
  release are not modified.

### Changed

- CLI version is 2.1.0, sourced from `minimal/Cargo.toml` and synchronized in
  `minimal/Cargo.lock`. The `proxybot update --version` help example uses the
  compiled package version.

### Notes

- Gateway remains **macOS Beta**, requires root and a separately supplied
  sing-box binary (GPL-3.0, not bundled), and has no Windows implementation.
- Windows x64 remains explicit-proxy only; copy-as-cURL is hidden there until
  PowerShell quoting is separately validated. Windows/Intel/phone physical
  device acceptance and root-isolated macOS Gateway acceptance remain
  unverified even though hosted CI covers both platforms.
- Release assets are checksum-verified only; macOS assets are **unsigned and
  not notarized** (ADR-0014). No SHA-checked build or CI result is a substitute
  for physical-device or root-isolated acceptance.

## [2.0.1] — 2026-12-25 (unpublished; superseded by 2.1.0)

Historical note only: this was a prepared local candidate that was **never
published**. No `minimal-v2.0.1` tag or GitHub Release was created. Its
MIN-2/MIN-3/MIN-4 (PB-01/PB-02/PB-03) fixes, hardening, and evidence are
included in 2.1.0. See `docs/status/2026-12-25-release-2.0.1.md` for the
superseded historical record.

## [2.0.0] — 2026-11-02

### Added

- Windows x64 explicit proxy, local web UI and CA-page source support, with a
  ZIP package and SHA-256 artifact in the manual release workflow.
- Windows CI for package integrity, server startup, CA delivery and local HTTP
  proxy capture.

### Fixed

- HTTP requests whose `Host` includes an IP address and port no longer panic
  while choosing an upstream authority.

### Changed

- Removed the unused Tauri/React application and its separate build/release
  toolchain. Gateway Beta and maintenance commands remain macOS-only.
- Releases can be built and published by pushing a matching `minimal-v2.0.0`
  tag; the release workflow checks it against the Cargo package version.

## [0.1.13] — 2026-10-29

Patch release for the self-update download path.

### Fixed

- `proxybot update` now passes `curl --output`; the 0.1.12 build wrote the archive
  to stdout and treated the output path as a URL. Update now verifies the
  checksum and replaces the binary correctly.

### Notes

- 0.1.12 already published the Gateway Beta/maintenance feature set to GitHub.
- 0.1.13 is the recommended latest release for external acceptance.

## [0.1.12] — 2026-10-29

Gateway Beta and maintenance release; next small version after GitHub v0.1.11.

### Added

- Gateway Beta: TUN + sing-box + Hudsucker path with TLS SNI rewrite, HTTP/80
  transparent-adapter handling, optional UDP/443 QUIC blocking, supervisor,
  launchd service, device identity metadata and per-device source-IP routing.
- CLI `uninstall` (prompts for data/verified CA, `--purge --yes`, Keychain
  handling) and `update` (release download, SHA-256 verification).
- Full `proxybot list`; focused top-level help; source/unknown identity UI.
- Release archives include LICENSE, THIRD_PARTY.md and uninstall.sh; no sing-box.

### Changed

- Explicit HTTP proxy remains Core; Gateway is Beta.
- Legacy pf `rdr` gateway hidden/unsupported.
- sing-box remains a user-supplied GPL-3.0 dependency.
- Product boundary docs, ADRs and lifecycle test scripts.

## [0.1.11] — 2026-10-24

- Passive sniff, TUN probe, HTTP proxy capture, WebSocket UI, SQLite history,
  CA setup and local web UI.
