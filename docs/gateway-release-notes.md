# Gateway Release (Rust WireGuard-first) — community release notes

- **Status:** **PREPARED FOR THE UPCOMING `minimal-v2.2.0` UNSIGNED COMMUNITY
  RELEASE (source version 2.2.0; tag/CI publication by supervisor).**
  Baseline audit: `main@549ef70` (2026-12-27). This branch creates no tag or
  GitHub Release and claims no Apple signing/notarization/Gatekeeper.
- **Important published-asset boundary:** the currently latest published GitHub
  Release `ProxyBot CLI v2.1.1` (`minimal-v2.1.1` -> commit `5eba36e`) is an
  **unsigned community CLI** usable for explicit HTTP proxy capture on
  macOS/Windows, but that tag predates the Rust WireGuard Gateway implementation
  (`wireguard_runtime.rs`, `wireguard_daemon.rs`, device registry, gateway
  handoff, doctor, Web UI panel). It does **not** contain the Gateway feature
  described here. Source version **2.2.0** — the upcoming `minimal-v2.2.0`
  release — includes the Rust WireGuard Gateway RC; until the tag is published,
  use a current source/local unsigned community build below.
- **Distribution decision:** open-source community edition; not distributed via
  the Apple App Store. See
  [ADR-0020](adr/0020-open-source-community-and-gateway-beta.md) and
  [ADR-0014](adr/0014-distribution-licensing-and-macos-signing.md) (GPL-3.0
  boundary retained; Apple signing gate superseded by ADR-0020).
- **Version/tag:** **2.2.0** is prepared for the upcoming `minimal-v2.2.0`
  annotated tag through `.github/workflows/minimal-release.yml`; the supervisor
  creates the tag and CI publishes. Existing tags/releases (including
  `minimal-v2.1.1`) are immutable history and are not moved/rewritten here.
- **Source mapping:** at publish time `release-manifest.json` records source
  tag/version/full commit, license/SBOM hashes, every artifact checksum and
  unsigned-community macOS status reports. The manifest rejects tampered
  checksums, missing notices/SBOM, forbidden sing-box/GPL archive entries and
  any forged signed/notarized claim.

## Open-source unsigned community policy

- macOS community artifacts are **unsigned community artifacts**: the release
  workflow performs **no Developer ID Application signing, no notarization, no
  stapling and no Gatekeeper verification**, and references no Apple credentials
  or secrets. Reports label them
  `distribution=open-source-community`, `signing=unsigned-community`,
  `status=unsigned-community-not-notarized`.
- On arm64 macOS the Rust linker may attach an **ad-hoc linker signature**
  (`adhoc,linker-signed`). That is a toolchain artifact, **not** Apple signing,
  not notarization and not a Gatekeeper acceptance; the release workflow does
  not run an ad-hoc signing step. This is disclosed rather than described as
  signed.
- Gatekeeper/quarantine behavior depends on download path, quarantine
  attributes and host/MDM policy. Unsigned archives may produce warnings or be
  blocked; no frictionless Gatekeeper acceptance is claimed, and do not disable
  Gatekeeper to follow these instructions.
- Windows artifacts are also unsigned (no Authenticode/SmartScreen claim).

## What is in the artifact

- MIT-licensed `proxybot` Rust CLI for macOS arm64/x64 and Windows x64.
- Rust-native **WireGuard Gateway Release Candidate, opt-in**
  (`proxybot gateway start --transport wireguard`): no root, TUN, pf, launchd or
  external sing-box; transport-confirmed peer identity; fail-closed UDP/QUIC/
  IPv6 policy and DNS relay. No physical-device acceptance is claimed (MIN-24
  matrix remains uncovered).
- **SingBox Beta compatibility**: root/TUN/pf/launchd plus an operator-supplied,
  unmodified external **GPL-3.0 sing-box** (tested baseline v1.14.4,
  `-tags with_gvisor`). **Sing-box is not bundled, linked, redistributed or
  modified** and is absent from every archive; the operator owns its GPL
  compliance. The legacy default `gateway start` remains SingBox Beta
  compatibility (MIN-26 decision; no GA/default switch).
- Explicit HTTP proxy / local web UI / CA / capture history and platform limits
  documented in [status](status.md) and [minimal README](../minimal/README.md).
- **MIN-26 decision:** Gateway stays **Beta**; WireGuard stays **RC opt-in**;
  explicit `--transport singbox` remains fallback/rollback; no GA or default
  switch is claimed. See ADR-0020.

## Install, start, connect, stop and rollback (macOS community edition)

### A. Latest published 2.1.1 assets (explicit HTTP proxy only; no Gateway code)

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version                  # currently published: 2.1.1
proxybot start                      # HTTP proxy :8088, web UI :8899, CA page :8090
# on device: Wi-Fi HTTP proxy = <Mac LAN IP>:8088; install CA from http://<Mac LAN IP>:8090/
proxybot stop                       # or Ctrl+C in foreground
proxybot uninstall                  # prompts; data/trusted CA removal only with --purge/--yes
```

The installer verifies the archive SHA-256 and installs to `~/.local/bin` by
default (`PROXYBOT_PREFIX` overrides). Existing 2.1.1 assets are unsigned/
unnotarized history and do not contain the Rust WireGuard Gateway code. Once
the supervisor publishes `minimal-v2.2.0`, the same installer will install
2.2.0 (or pin `PROXYBOT_VERSION=2.2.0`).

### B. Current source version 2.2.0 / local unsigned community build (includes Gateway RC)

```bash
# From a clean checkout of this repository (source version 2.2.0); requires Rust/Cargo on macOS:
sh minimal/package.sh
# archive: minimal/dist/proxybot-min-$(uname -m | sed 's/arm64/aarch64-apple-darwin/;s/x86_64/x86_64-apple-darwin/').tar.gz
shasum -a 256 -c minimal/dist/proxybot-min-*-apple-darwin.tar.gz.sha256
PROXYBOT_LOCAL_ARCHIVE="$PWD/minimal/dist/$(ls minimal/dist | grep 'proxybot-min-.*\.tar\.gz$' | head -1)" \
  PROXYBOT_PREFIX="$HOME/.local/bin" sh minimal/install.sh
proxybot --version
```

`minimal/package.sh` builds an unsigned community archive containing `proxybot`,
`LICENSE`, `THIRD_PARTY.md`, `THIRD_PARTY_INVENTORY.json`,
`THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_LICENSES.md` and `uninstall.sh`, with
a `.sha256` sidecar; no sing-box/GPL binary is present. Local/unsigned guidance
is the same as above (no Apple signing claim; Gatekeeper may warn).

Start the Core explicit proxy in terminal 1 (local capture proxy required by
Gateway):

```bash
proxybot start --no-open --data-dir "$HOME/.proxybot-data"
```

#### WireGuard RC opt-in (no root/TUN/pf/sing-box)

```bash
# terminal 2 (normal user; same data dir as proxybot start if using --data-dir)
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway status
# Device: import the one-time WireGuard config/QR; IPv4 TCP/80+443 captured,
# UDP/53 relayed, other UDP/QUIC and IPv6 blocked by design.
proxybot gateway stop              # releases daemon/lease/ports; restore device Wi-Fi automatic
proxybot gateway doctor            # typed preflight/rollback diagnostics
```

If the Gateway fails, run `proxybot gateway stop`, verify `gateway status` /
`gateway doctor` show no held lease, restore device networking to automatic,
and fall back to the explicit HTTP proxy (or explicit SingBox Beta path below).
WireGuard peers, device registry rows and SQLite capture history are preserved
across stop/switch.

#### SingBox Beta compatibility fallback/rollback (root + operator sing-box)

```bash
proxybot start --no-open --data-dir "$HOME/.proxybot-data"
# operator supplies an unmodified sing-box v1.14.4-compatible built with -tags with_gvisor
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
proxybot gateway status
sudo proxybot gateway stop         # repeated stop is safe; restores pf/forwarding
# Device: Wi-Fi gateway = Mac LAN IP, HTTP proxy off, restore automatic when stopped.
```

`--block-quic` and `--devices <file>` remain explicit SingBox Beta options;
`--block-quic` is rejected for WireGuard. Removing the installed CLI:
`proxybot uninstall` (keeps data unless `--purge`/`--yes` is explicitly used;
system CA removal may require sudo). No user profile/CA/capture data is removed
by default.

## Archive contents and verification

Each macOS tarball contains:

- `proxybot`, `LICENSE`, `THIRD_PARTY.md`, `THIRD_PARTY_INVENTORY.json`,
  `THIRD_PARTY_SBOM.cdx.json`, `THIRD_PARTY_LICENSES.md`, `uninstall.sh`.
- Windows ZIP: `proxybot.exe` plus the same notice/inventory/SBOM/license files.
- No archive contains sing-box or a GPL-only Rust crate; package checks, CI and
  the release manifest reject forbidden entries.

The next tag release adds `release-manifest.json` with source tag/version/commit,
artifact checksums, license/SBOM hashes and unsigned-community macOS status
reports (`signing-report-<target>.json`); reports must contain
`distribution=open-source-community`, `signing=unsigned-community`,
`developerIdSigned=false`, `notarized=false`, `stapled=false`,
`gatekeeperVerified=false`, `status=unsigned-community-not-notarized`. The
manifest rejects a report claiming signed/notarized status.

```bash
shasum -a 256 -c proxybot-min-aarch64-apple-darwin.tar.gz.sha256
python3 - <<'PY'
import hashlib, json
m = json.load(open('release-manifest.json'))
assert m['distribution']['appleSigningRequired'] is False
assert all(r['status'] == 'unsigned-community-not-notarized' for r in m['signing']['macos'])
for item in m['artifacts']:
    assert hashlib.sha256(open(item['name'], 'rb').read()).hexdigest() == item['sha256'], item['name']
print(m['source']['tag'], m['source']['commit'], 'unsigned assets verified')
PY
```

## Licensing and notices

- ProxyBot is MIT (`LICENSE`); third-party components are listed in
  `THIRD_PARTY.md`, `THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json`
  and `THIRD_PARTY_LICENSES.md`.
- `cargo-deny 0.22.3` pins `deny.toml`; release supply-chain checks
  advisories/licenses/sources and `generate_license_inventory.py --check`.
  Current audit: 300 locked packages (297 external), 258 release-graph union
  packages (255 external), 42 lock-only non-release packages, no GPL/AGPL-only
  Rust release dependency, **6 license-text `UNKNOWN` packages**
  (`alloc-stdlib 0.2.4/0.3.0`, `asn1-rs-impl 0.2.0`, `boringtun 0.7.1`,
  `ioctl-sys 0.6.0`, `tun 0.5.5`) explicitly preserved. This is an engineering
  notice bundle, **not legal advice or completed legal clearance**; qualified
  review remains recommended.
- sing-box is external GPL-3.0, not distributed; see
  [docs/legal/sing-box.md](legal/sing-box.md) and
  [dependency audit](legal/gateway-dependency-audit.md).

## Boundaries before any future publication

- The supervisor must create the annotated `minimal-v2.2.0` tag and let CI
  publish via `minimal-release.yml`; this branch creates no tag/Release.
  Hosted CI, version/lock consistency, release manifest, checksums, archive
  contents/no-sing-box and unsigned community reports must pass; the tag job
  records 2.2.0. Historical `minimal-v2.1.1` assets remain unchanged.
- Physical iPhone/Android/desktop WireGuard matrix (MIN-24) remains
  uncovered/BLOCKED; no physical acceptance is claimed. Under the community
  scope it is recommended Canceled/non-blocking for Beta/Preview; any future GA
  claim requires completing it.
- No App Store, Developer ID, notarization, stapling or Gatekeeper acceptance is
  claimed. Gatekeeper may warn/block unsigned community binaries.
- Windows real-device/Intel physical lanes remain canceled/unverified history;
  no new claim is made.
