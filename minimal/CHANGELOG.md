# ProxyBot minimal changelog

## [Unreleased] — 2.1 work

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
