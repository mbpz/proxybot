# Gateway open-source delivery closure (MIN-23 / MIN-24 / MIN-26 / MIN-15)

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/gw-opensource-closure` at
  `.agents/worktrees/claude-gw-opensource-closure`
- **Base:** `main@5e0fca8c87e5a2f3487f0c1e1f3a3d63440ba7ca` (D6-K accepted).
- **Status:** **independently reviewed and merged into `main` at `d025336`.**
  The review found no additional code blockers; combined main tests passed.
  This work created no new published artifact; no Apple-signed/notarized/
  Gatekeeper claim; no physical device acceptance claim; no Rust business-code
  change.
- **Owner decision applied:** open-source community edition, downloadable/
  installable/usable outside the Apple App Store; real Apple Developer ID/
  notarization/stapling/Gatekeeper/Apple credentials are **no longer blockers**;
  artifacts are truthfully **unsigned community** artifacts (no Apple signing
  claim). See ADR-0020.

## 0. Direct-use conclusion (open-source user)

**Yes for the unsigned community CLI, with a precise boundary:**

1. **Published `minimal-v2.1.1` (tag `5eba36e`, 2026-12-26)** is a downloadable,
   installable, checksum-verified **unsigned community CLI** for the supported
   explicit HTTP proxy + local Web UI + CA workflow on macOS and Windows x64.
   Existing evidence records 10 verified assets, hosted CI/release runs
   `51889312128`/`51890630390`, local `rc-smoke` PASS=25, and clean hosted VM
   install/System-keychain PASS=87/0 (VM, not physical Mac).
2. **That published 2.1.1 tag predates the Rust WireGuard Gateway code.** The
   `minimal-v2.1.1` tree contains only `minimal/src/gateway.rs` and
   `gateway_run.rs`; the WireGuard data plane/daemon/registry/handoff/doctor/UI
   files were added after `5eba36e`. Therefore the **published 2.1.1 download
   does not include the Rust WireGuard Gateway RC**. To use the Gateway RC
   today an open-source user must build/install the current source unsigned
   community archive (exact steps below) or wait for the owner to publish a new
   unsigned community release from current code. This branch creates no tag or
   Release.
3. **Gatekeeper/Apple signing is not a blocker under ADR-0020, and is not
   claimed.** Community macOS artifacts are unsigned / not Developer ID signed /
   not notarized; the release workflow has no Apple secrets/signing step. On
   arm64 macOS the Rust linker attaches an ad-hoc linker signature
   (`flags=0x20002(adhoc,linker-signed)`, `Signature=adhoc`), which is toolchain
   behavior, **not** Apple signing, notarization or Gatekeeper acceptance. Users
   may see Gatekeeper warnings/blocks depending on download path/policy.
4. **Gateway remains Beta** with WireGuard **RC opt-in** and legacy SingBox Beta
   default/fallback; no GA/default switch/stable Gateway Release. Physical
   iPhone/Android/desktop WireGuard matrix remains uncovered; no physical
   acceptance is claimed.

## 1. Exact reproducible steps (macOS unsigned community edition)

### A. Published 2.1.1 artifact — explicit HTTP proxy only

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version                     # expected current published: 2.1.1
proxybot start                         # HTTP proxy :8088, Web UI :8899, CA page :8090
# Device: same LAN, Wi-Fi HTTP proxy = <Mac LAN IP>:8088; install/trust CA from http://<Mac LAN IP>:8090/
proxybot stop                          # or Ctrl+C; restore device Wi-Fi proxy automatic
proxybot uninstall                     # prompts; data/trusted CA removal only with --purge/--yes
```

This downloads an unsigned community tarball (published 2.1.1 predates Rust
WireGuard Gateway code). SHA-256 is verified by `install.sh`; no Apple
signing/Gatekeeper verification is claimed.

### B. Current source/local unsigned community build — includes Gateway RC

```bash
# From a clean checkout of current main/source; Rust/Cargo required on macOS:
sh minimal/package.sh
ls minimal/dist/proxybot-min-*-apple-darwin.tar.gz.sha256
(cd minimal/dist && shasum -a 256 -c proxybot-min-*-apple-darwin.tar.gz.sha256)
PROXYBOT_LOCAL_ARCHIVE="$PWD/minimal/dist/$(ls minimal/dist | grep 'proxybot-min-.*\\.tar\\.gz$' | head -1)" \\
  PROXYBOT_PREFIX="$HOME/.local/bin" sh minimal/install.sh
proxybot --version
```

Local audit build (this branch, temp Cargo target) produced:

- binary SHA-256 `c529cb90abdc7134458b8e7bf122e9d209cca674089374d549b8a9c51ec88e54`
  (9.7 MiB, Mach-O arm64) for the temp-target build; `minimal/package.sh`
  produced local unsigned archive
  `minimal/dist/proxybot-min-aarch64-apple-darwin.tar.gz` with SHA-256
  `e9f611fb5ff3e6e5f40289bd4b45935b76175a296eba219c8d2c83861ebc48bd`
  (local build artifact, gitignored/not committed/published). Archive contents:
  `proxybot`, `LICENSE`, `THIRD_PARTY.md`, `THIRD_PARTY_INVENTORY.json`,
  `THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_LICENSES.md`, `uninstall.sh`; no
  sing-box entry. `sh minimal/rc-smoke-test.sh` passed checksum/install/
   start/HTTP/HTTPS/stop/uninstall/user-data-retention **PASS=25 FAIL=0**.

### C. Gateway connect / stop / rollback

```bash
# terminal 1: Core explicit proxy/local capture entry (normal user)
proxybot start --no-open --data-dir "$HOME/.proxybot-data"

# terminal 2: WireGuard RC opt-in (no root/TUN/pf/launchd/sing-box)
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway status
proxybot gateway stop                  # releases daemon/lease/ports

# Fallback/rollback: explicit SingBox Beta compatibility (root + external sing-box)
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
proxybot gateway doctor
sudo proxybot gateway stop
```

- WireGuard: import the one-time WireGuard config/QR on the device; IPv4
  TCP/80+443 enter capture, UDP/53 relays, other UDP/QUIC and IPv6 fail closed.
  No root/TUN/pf/sing-box required.
- SingBox Beta compatibility: device Wi-Fi **gateway** = Mac LAN IP, HTTP proxy
  off; operator supplies unmodified GPL-3.0 sing-box v1.14.4-compatible built
  with `-tags with_gvisor` (ProxyBot never bundles/modifies it).
- After stopping, restore device Wi-Fi/proxy to automatic. If Gateway fails,
  run `proxybot gateway stop`, confirm `gateway status`/`gateway doctor` show no
  held lease, restore device networking, and fall back to explicit HTTP proxy or
  explicit SingBox Beta path. Switching/stopping preserves WireGuard peers,
  device registry rows and SQLite capture history.
- Uninstall: `proxybot uninstall` only removes binary (and optionally data/CA
  with explicit `--purge`/`--yes`; system CA removal may require sudo). Default
  does not remove user capture/CA data.

## 2. Audit and actual local reruns (this worktree)

### Implementation/evidence audit (MIN-16–22, 25, 29, 40–42)

- Rust WireGuard Gateway implementation is present on main across core/engine/
  CLI/web: transport boundary + exclusivity lease, boringtun/smoltcp WireGuard
  data plane, peer config/key/QR lifecycle, authenticated handoff +
  WireGuard-confirmed device registry, DNS/UDP/QUIC/IPv6 fail-closed policy,
  gateway Web UI/health timeline, transparent-adapter timeouts (MIN-40), detached
  daemon/soak baseline (MIN-41), supply-chain/license gate (MIN-42), SingBox
  compatibility/doctor/migration (MIN-29), and engine-owned Gateway runtime
  (MIN-49). Existing reports/evidence are retained under `docs/status/` and
  `docs/status/evidence/min23|min24|min29/`.
- MIN-24 acceptance matrix machine-readable/human evidence retained; R9-D
  physical matrix remains **BLOCKED/UNEXECUTED** (no physical iPhone/Android/
  desktop WireGuard client; read-only probe again found `adb devices -l` empty,
  no `devicectl`, no `wg`, no WireGuard apps in `/Applications`). Prior Mi 10 is
  explicit proxy only; hosted VM/loopback are not physical acceptance.

### Commands actually rerun (local macOS 27.3.1 arm64, Rust/Cargo 1.100.1)

| Gate | Result |
| --- | --- |
| `cargo test --locked --manifest-path crates/Cargo.toml` (temp `CARGO_TARGET_DIR`) | **PASS**: 13 suites; core 3+18, engine lib 177 passed/6 ignored, engine_contract 5, gateway_compat 1, gateway_lease 1 (+1 helper ignored), gateway_runtime 3, min39 7, min50 5, min51 8, runtime_contract 2; no failures |
| Targeted `cargo test ... --test gateway_runtime_contract --test gateway_compat_contract --test gateway_lease_contract` | **PASS**: runtime 3, compat 1, lease 1 (+1 helper ignored) |
| `cargo test --locked --manifest-path minimal/Cargo.toml` | **PASS**: main 43 + `tests/min39_profile` 8, 0 failed |
| `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets --no-deps -- -D warnings` | **PASS** |
| Boundary checks (`crates/proxybot-core`, `crates/proxybot-engine`) | **PASS** (`BOUNDARY CHECK OK`, `ENGINE BOUNDARY CHECK OK`; no Rune) |
| `cargo build --release --locked --manifest-path minimal/Cargo.toml` (temp target) | **PASS**; arm64 Mach-O 9.7 MiB, binary SHA-256 `c529cb90...` |
| Gateway CLI compat smoke `docs/status/evidence/min29/lite-gateway-compat-smoke.py` | **PASS 58/58**, `MIN29_GATEWAY_COMPAT_SMOKE_PASS` (labels/doctor/no user-path exec/no key leak/lease exclusivity/WireGuard start-stop/default not flipped/rollback/data preserved) |
| MIN-49 CLI smoke | **PASS 27/27**, `MIN49_GATEWAY_CLI_SMOKE_PASS` |
| Lite runtime smoke | First attempt failed at external `example.com` TLS MITM response check (network-dependent); isolated rerun **PASS 27/27**, `LITE_RUNTIME_SMOKE_PASS` (HTTP/transparent/WS/TLS MITM/captures/restart/cleanup); no product code change; transient external dependency noted |
| `sh minimal/package.sh` + `sh minimal/rc-smoke-test.sh` | **PASS**; archive SHA-256 `e9f611fb...`, `SMOKE RESULT: PASS (PASS=25 FAIL=0)` |
| `bash .github/scripts/test-release-assets-and-signing.sh` (updated unsigned policy) | **PASS=7** (inventory; unsigned report manifest deterministic; forged signed claim rejected; checksum tamper/sing-box rejected; workflow no Apple secrets/gates; build<unsigned report<package/upload; tag-only/trial guards) |
| `bash .github/scripts/test-validate-release-tag.sh` | **PASS=11** |
| `python3 minimal/tools/generate_license_inventory.py --check` | **PASS**: `LICENSE_INVENTORY_CHECK: OK`, locked=300 external=297 release_union=258 release_external=255 missing_text=6 |
| Pinned `cargo-deny 0.22.3 --offline ... check advisories licenses sources` | **PASS**: advisories ok, licenses ok, sources ok |
| `node minimal/web/ui-regression.test.cjs` | **PASS 9/9** |
| `codesign -dv --verbose=4` on local release binary | `Format=Mach-O thin (arm64)`, `flags=0x20002(adhoc,linker-signed)`, `Signature=adhoc`, `Identifier=proxybot`; not Developer ID/not notarized; disclosed truthfully |

## 3. MIN-23 closure audit (open-source scope)

- **Release artifact/checksum/license/SBOM:** local package archive contains all
  required binary/notices/inventory/SBOM/license texts/uninstaller, sidecar
  checksum verifies, no sing-box/GPL entry; deterministic license inventory
  check passes (300 locked / 297 external / 258 release union / 255 external
  release components; 458 license/notice files across 249/255 crates; **6
  explicitly UNKNOWN license-text crates preserved**: `alloc-stdlib 0.2.4/0.3.0`,
  `asn1-rs-impl 0.2.0`, `boringtun 0.7.1`, `ioctl-sys 0.6.0`, `tun 0.5.5`);
  CycloneDX 1.5 SBOM generated; no GPL/AGPL-only Rust dependency in release
  graph; `cargo-deny` advisories/licenses/sources pass.
- **No default GPL sing-box dependency:** `git ls-files` shows only ProxyBot
  config/examples/docs references, no bundled/vendored sing-box binary/source;
  package archive and release manifest reject any `sing-box|gpl-3` entry; the
  Rust WireGuard RC opt-in path does not invoke/link sing-box. SingBox Beta
  compatibility remains operator-supplied external GPL-3.0; no bundling.
- **Apple signing blocker removed:** `.github/workflows/minimal-release.yml`
  no longer references Apple secrets, `macos-signing-preflight`,
  `macos-sign-and-notarize` or Developer ID; it creates unsigned-community
  status reports (`distribution=open-source-community`,
  `signing=unsigned-community`, `developerIdSigned=false`, `notarized=false`,
  `stapled=false`, `gatekeeperVerified=false`,
  `status=unsigned-community-not-notarized`). `generate-release-manifest.py`
  requires these reports and rejects missing reports or forged signed/notarized
  claims; `test-release-assets-and-signing.sh` PASS=7. Legacy
  `macos-signing-preflight.sh`/`macos-sign-and-notarize.sh` remain optional
  unused helpers; no real Apple signing/notarization/Gatekeeper receipt exists
  or is claimed.
- **Legal boundary:** engineering inventory/SBOM/notices are not legal advice
  or legal clearance; qualified GPL/third-party review was not performed; the
  six `UNKNOWN` texts remain disclosed (not silently cleared). Under the
  open-source community scope (no App Store; no Apple signing requirement), the
  engineering release path is sufficient; **recommend supervisor mark MIN-23
  Done** with this disclosed boundary.

## 4. MIN-26 decision (recorded in ADR-0020)

- Gateway remains **Beta**; Rust WireGuard remains **Release Candidate,
  opt-in** (`--transport wireguard`); legacy `gateway start` default remains
  **SingBox Beta compatibility**; explicit `--transport singbox` remains
  fallback/rollback; switching preserves peer/device/history data.
- No GA, no default switch, no stable Gateway Release. Physical iPhone/Android/
  desktop WireGuard matrix is incomplete and is not claimed. Any future GA/
  default change needs a new owner decision + complete physical matrix +
  hardening/legal gates.
- **Recommend supervisor mark MIN-26 Done as this explicit Beta/RC decision**
  (not as GA completion).

## 5. MIN-24 boundary and recommendation

- Existing automated/local/hosted evidence and MIN-24 matrix are retained; no
  new physical acceptance claim. R9-D physical matrix (3 device classes × 9
  checks) remains BLOCKED/UNEXECUTED; probe this run again found no Android/iPhone/
  desktop WireGuard client.
- **Recommend supervisor mark MIN-24 Canceled / non-blocking for the open-source
  community Preview**, with evidence retained; any future GA claim must re-open
  and complete the physical matrix. Do not mark it Done as physical acceptance.

## 6. MIN-15 parent cleanup recommendation

MIN-23 closure (unsigned community engineering release path) plus the explicit
MIN-26 Beta/RC/default decision retire the former requirement that an open
parent must deliver a GA/default switch. **Recommend supervisor close/clean
MIN-15 as Done for community-release closure (or Canceled as the retired
GA-umbrella tracking issue)**; no open parent requiring future GA or Apple
signing should remain.

## 7. Files changed and boundaries

- New ADR: `docs/adr/0020-open-source-community-and-gateway-beta.md`; ADR index
  updated; old ADR-0014 content retained with signing gate marked superseded.
- Release CI/scripts updated (scripts allowed; **no Rust/business code**):
  `.github/workflows/minimal-release.yml` (unsigned community, no Apple
  secrets/signing), `.github/scripts/generate-release-manifest.py` (requires
  unsigned reports; rejects forged signed claims; records distribution policy),
  `.github/scripts/test-release-assets-and-signing.sh` (unsigned policy
  regression PASS=7), `.github/workflows/minimal-trial-build.yml` comment.
- Docs updated: `docs/gateway-beta.md`,
  `docs/gateway-compatibility-migration.md`, `docs/gateway-release-notes.md`,
  `docs/gateway-release-acceptance-matrix.md`, `docs/release-checklist.md`,
  `docs/releasing.md`, `docs/legal/sing-box.md`,
  `docs/legal/gateway-dependency-audit.md`, `docs/status.md`, `docs/roadmap.md`,
  `docs/getting-started.md`, `docs/index.md`, `docs/zh/getting-started.md`,
  `docs/zh/index.md`, `minimal/README.md`, `minimal/THIRD_PARTY.md`,
  `minimal/CHANGELOG.md` (`[Unreleased]` docs/CI only), `README.md`,
  `README.zh-CN.md`.
- No change to `desktop/**`, desktop release/inventory/preview workflow/README,
  `minimal/src/**`, `minimal/tools/**`, `crates/**`, tags/Releases/main/push/
  Linear. Rust CLI help strings still contain historical "until MIN-26" wording
  (not business-code edited per task); behavior/default is unchanged and docs/
  ADR reflect the completed decision.
- Evidence: `docs/status/evidence/gateway-opensource-closure/` with
  `MANIFEST.sha256` (local logs/results sanitized; no capture bodies/private
  keys/real secrets/host absolute paths).

## 8. Recommended Linear states (supervisor action; not modified here)

| Issue | Recommendation |
| --- | --- |
| MIN-23 | **Done** — open-source unsigned community engineering release closure; Apple signing blocker removed; six `UNKNOWN` texts/legal non-advice disclosed; no signed/notarized claim |
| MIN-26 | **Done** — explicit Beta/RC opt-in/fallback decision (ADR-0020); not GA/default-switch completion |
| MIN-24 | **Canceled / non-blocking** for community Preview; existing evidence retained, physical matrix uncovered, no physical acceptance claim |
| MIN-15 | **Done** (community-release closure) or **Canceled** (retired GA-umbrella tracking); do not remain open requiring GA |

## 9. Residual non-claims / next owner action

- No new tag/Release published here; existing published 2.1.1 predates Rust
  WireGuard Gateway. Owner/supervisor action if a downloadable Gateway build is
  desired: create a new version/tag and let the unsigned community workflow
  publish (CI/manifest/checksum/license/no-sing-box/unsigned reports must pass).
- Physical iPhone/Android/desktop WireGuard matrix, Windows/Intel physical
  lanes and clean external-Mac Gatekeeper acceptance are not claimed.
- No App Store listing, Apple Developer ID signature, notarization, stapling or
  Gatekeeper verification; no legal clearance/opinion.
