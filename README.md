# ProxyBot

**English** | [简体中文](README.zh-CN.md)

[![Minimal CLI CI](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml/badge.svg)](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest CLI release](https://img.shields.io/github/v/release/mbpz/proxybot?filter=minimal-v*&label=cli)](https://github.com/mbpz/proxybot/releases)

ProxyBot is a lightweight MITM traffic debugger for mobile and test devices.
One Rust binary provides an explicit HTTP proxy, a local web UI, a locally
generated CA, and an optional macOS Gateway Beta (Rust-native WireGuard-first;
explicit SingBox Beta compatibility uses a separately installed GPL-3.0
sing-box that is never bundled). ProxyBot is an open-source community edition
distributed outside the Apple App Store; macOS community artifacts are
unsigned / not Developer ID signed / not notarized (ADR-0020).

**Upcoming release:** source version **2.2.0** is prepared for the upcoming
`minimal-v2.2.0` tag/CI publication and includes the Rust WireGuard Gateway RC.
The latest **published** release remains **2.1.1** until the supervisor creates
the tag and CI publishes; 2.1.1 predates the Rust WireGuard Gateway code.

Use ProxyBot only on devices, applications, and networks you own or are
authorized to test. Captured traffic, private keys, and certificates are
sensitive.

## Features

- **HTTP/HTTPS capture** — explicit proxy for macOS and Windows x64; no admin
  rights required.
- **Live web UI** — real-time requests, method/status/source filters, decrypted
  headers and bodies, WebSocket frames, and TLS/SNI diagnostics.
- **Capture tools** — SQLite history, full-window or exact-host HAR export, and
  Copy as cURL for `sh`/`zsh` on macOS.
- **Rules** — editable YAML app classification by domain suffix and a
  passthrough list for pinned apps.
- **Gateway Beta** — macOS-only transparent Gateway. The Rust-native WireGuard
  Release Candidate opt-in path needs no root/TUN/pf/sing-box; the explicit
  SingBox Beta compatibility path keeps the TUN + external GPL-3.0 sing-box
  boundary. No sing-box binary/source is bundled. See [Gateway Beta](docs/gateway-beta.md).

## Install

**macOS** — downloads the matching release archive, verifies SHA-256, and
installs to `~/.local/bin`:

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version
```

The latest **published** `2.1.1` release is an unsigned community release for
explicit HTTP proxy capture; its tag (`5eba36e`) predates the Rust WireGuard
Gateway code. Source version **2.2.0** is prepared for the upcoming
`minimal-v2.2.0` tag/CI publication and includes the Rust WireGuard Gateway RC.
Until that tag is published, build/install the unsigned community source
archive (2.2.0) for Gateway:

```bash
sh minimal/package.sh
(cd minimal/dist && shasum -a 256 -c proxybot-min-*-apple-darwin.tar.gz.sha256)
PROXYBOT_LOCAL_ARCHIVE="$PWD/minimal/dist/$(ls minimal/dist | grep 'proxybot-min-.*\.tar\.gz$' | head -1)" \
  PROXYBOT_PREFIX="$HOME/.local/bin" sh minimal/install.sh
proxybot --version                     # source build: proxybot 2.2.0
```

These are **unsigned community** artifacts: no Developer ID signing,
notarization, stapling or Gatekeeper verification is required or claimed. The
arm64 Rust linker may attach an ad-hoc linker signature (not Apple signing);
Gatekeeper may warn or block depending on download path/policy — do not disable
Gatekeeper. See [Gateway community release notes](docs/gateway-release-notes.md).

**Windows x64** — download the ZIP and `.sha256` from the
[latest release](https://github.com/mbpz/proxybot/releases), verify the
checksum, extract it, and run `proxybot.exe start`. See the
[Windows instructions](minimal/README.md#windows-x64) for the exact PowerShell
commands.

## Quick start

```bash
proxybot start
```

ProxyBot prints the addresses to use:

```text
Web UI          http://127.0.0.1:8899
Explicit proxy  <LAN IP>:8088
CA page         http://<LAN IP>:8090/
```

1. Connect the test device to the same network and set its HTTP proxy to
   `<LAN IP>:8088`.
2. Open `http://<LAN IP>:8090/` on the device and install the ProxyBot CA.
3. On iOS, also enable full trust in **Settings → General → About →
   Certificate Trust Settings**. On Android, install it as a user CA.
4. Browse to `https://example.com`; traffic appears in the **Live** tab.

The explicit proxy does not change the host computer's routing. A stopped
ProxyBot only affects applications configured to use it.

## Web UI

- **Live** — inspect requests, filter by app, host, path, method, status, or
  source, and open decrypted request/response details.
- **WebSocket** — browse captured frames grouped by host.
- **TLS** — see intercepted SNI attempts, passthrough state, and troubleshooting
  hints for handshake failures.
- **Rules** — edit app classification rules; changes reload immediately.
- **Setup** — proxy and CA setup instructions, CA download, and QR code.

## Gateway Beta (macOS)

Gateway is the macOS Beta feature for devices that cannot use an HTTP proxy.
It has two explicitly selected backends. **MIN-26 decision (ADR-0020,
2026-12-27): Gateway stays Beta, WireGuard stays Release Candidate opt-in, the
legacy default remains SingBox Beta compatibility, and there is no GA/default
switch or stable Gateway Release.**

- **SingBox (Beta compatibility)** — the unchanged default `gateway start`.
  Requires root, macOS TUN/pf and a separately installed, unmodified GPL-3.0
  sing-box v1.14.4-compatible binary built with `-tags with_gvisor`; ProxyBot
  does not bundle or redistribute it.
- **WireGuard (Release Candidate, opt-in)** — selected only with
  `--transport wireguard`; Rust-native and requires no root/TUN/pf/launchd or
  sing-box. Explicit `--transport singbox` remains the fallback/rollback.

Both backends share one engine-owned host-wide exclusivity lease and never run
in parallel; switching keeps WireGuard peer state, device registry, legacy
Gateway state and SQLite history intact. `proxybot gateway doctor` renders a
typed compatibility report (root/TUN/pf, sing-box availability, version hints,
lease conflicts, WireGuard RC prerequisites and migration hints); unknown
checks are never reported as success. Physical iPhone/Android/desktop WireGuard
matrix evidence remains uncovered (MIN-24); under community Preview scope it is
recommended Canceled/non-blocking, not claimed as physical acceptance.

```bash
# Terminal 1: normal HTTP proxy used by either Gateway backend
proxybot start --no-open

# WireGuard Release Candidate opt-in (no root/TUN/pf/sing-box)
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway status
proxybot gateway stop              # release lease/ports; restore device networking automatic

# Fallback/rollback: SingBox Beta compatibility (root + operator-supplied sing-box)
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
sudo proxybot gateway stop
proxybot gateway doctor
```

On the device import the one-time WireGuard config/QR for WireGuard, or set
Wi-Fi **gateway** to the Mac's LAN IP with HTTP proxy off for SingBox; restore
device networking to automatic when the Gateway is stopped. Source version **2.2.0** (prepared for upcoming `minimal-v2.2.0`) includes the
Rust WireGuard Gateway RC; published 2.1.1 predates it. Build/install current
source until the supervisor tags and CI publishes the unsigned 2.2.0 assets.

Gateway is Beta. Neither backend decrypts UDP, QUIC or DNS; certificate-pinned
apps may fail; networking is not automatically reconfigured after Wi-Fi or IP
changes. Restore the device to automatic networking when the Gateway is not
running. See the [Gateway guide](docs/gateway-beta.md),
[compatibility/migration/rollback matrix](docs/gateway-compatibility-migration.md)
and [community release notes](docs/gateway-release-notes.md).

## Commands

| Command | Purpose |
| --- | --- |
| `proxybot start` | Start the explicit HTTP proxy and web UI. Supports `--no-open`, `--lan-ip`, `--proxy-port`, `--web-port`, `--ca-port`, and `--data-dir`. |
| `proxybot gateway start \| stop \| status` | Manage the macOS Gateway Beta (default SingBox Beta compatibility; `--transport wireguard` selects the RC opt-in). |
| `proxybot gateway doctor` | Typed compatibility preflight (selection, lease, root/TUN/pf, sing-box availability, WireGuard RC prerequisites, migration hints). |
| `proxybot gateway install-service \| uninstall-service` | Install or remove the explicit-start LaunchDaemon. |
| `proxybot rules path \| show \| reset` | Inspect or reset app classification rules. |
| `proxybot update [--version X]` | macOS: download, checksum-verify, and replace the CLI binary. |
| `proxybot uninstall [--purge] [--yes]` | macOS: remove the binary and optionally captured data and the matching trusted CA. |
| `proxybot list` | Print the full command reference, including diagnostic tools. |

## Data and CA

```text
macOS:   ~/Library/Application Support/ProxyBot/
Windows: %LOCALAPPDATA%\ProxyBot\
```

The data directory is a single-writer **profile** containing `ca.key`,
`ca.pem`, `history.sqlite`, `rules/`, and the runtime control files
`profile.lock` and `profile.json`. Override it with `--data-dir <dir>` or
`PROXYBOT_DATA_DIR`. A second `proxybot start` on the same profile fails with a
clear busy message (existing owner version/UI URL and a `--data-dir` hint)
instead of sharing or stealing the profile; use a different `--data-dir` to run
another instance in parallel. The OS lock is authoritative and is released on
normal exit or crash. Schema generation/read-write compatibility is negotiated
before any database write. See
[profile lease, discovery and schema protocol](docs/profile-lease-protocol.md).
Never share `ca.key`, captured payloads, or access tokens.

CA trust is stored outside the data directory (macOS Keychain, iOS profile, or
Android user trust). On macOS, `proxybot uninstall --purge --yes` removes the
verified ProxyBot CA from matching keychains, but profiles and trust settings
on phones must be removed manually. System Keychain removal may require
`sudo`.

## Status and limitations

- **Latest published release:** ProxyBot CLI **2.1.1** for macOS arm64/x64 and
  Windows x64 ([release notes](docs/status/2026-12-26-release-2.1.1.md)).
  **Upcoming prepared release:** source version **2.2.0** for
  `minimal-v2.2.0` (unsigned community build, includes Rust WireGuard Gateway
  RC opt-in, Gateway Beta/legacy SingBox Beta default, physical matrix not
  complete, no Apple signing/notarization/Gatekeeper claim); tag/CI
  publication is a supervisor action and not yet performed. See
  [Gateway community release notes](docs/gateway-release-notes.md) and
  [2.2.0 changelog](minimal/CHANGELOG.md).
- **HTTP proxy** is the supported Core mode. It only captures applications that
  honor the configured proxy; certificate-pinned apps may reject interception
  and can be added to the passthrough list.
- **Windows x64** provides the CLI, explicit HTTP proxy, web UI, rules, and HAR
  export. Physical-device acceptance is not complete; hosted CI is not a
  hardware validation claim.
- **Gateway Beta** is macOS only and has additional routing and compatibility
  limits. It is not covered by the Core HTTP-proxy support claim.
- **Signing/distribution:** open-source community edition outside the App Store
  (ADR-0020). Published 2.0.0/2.1.1 and the upcoming 2.2.0 community macOS archives are
  checksum-verified **unsigned / not Developer ID signed / not notarized**
  artifacts; the release workflow requires no Apple credentials and performs no
  Developer ID or ad-hoc signing step or notarization/Gatekeeper verification
  (arm64 linker ad-hoc signature may exist as toolchain behavior; not Apple
  signing). Gatekeeper may warn or block depending on download path/policy. No
  Apple-signed/notarized/Gatekeeper-verified release is claimed.
- **Native desktop shell (Rune, PB2-D0 / PB2-D3 / MIN-32/43/47/34):** the pinned-Rune
  D3 production shell with real `proxybot-engine`/`proxybot-core` backend, D2 profile
  lease lifecycle, real SQLite/CA/listeners, typed Tokio bridge and entry-gate release
  budgets is merged into `main`. It remains separate from the shipping app and adds no
  Rune dependency to `minimal/`/core/engine. `desktop/Cargo.toml`/lock include allowed local
  `proxybot-core`/`proxybot-engine` path deps with the fixed Rune pin/lock closure and
  refreshed pin hash. Local macOS arm64 release budgets pass; Windows real-window
  runtime, physical OS IME/Cmd/VoiceOver, distribution signing/notarization and
  final packaging remain BLOCKED or unverified. See [desktop/README.md](desktop/README.md),
  [desktop shell contract](docs/desktop-shell-contract.md),
  [desktop traffic contract](docs/desktop-traffic-contract.md) and
  [ADR-0019](docs/adr/0019-rune-native-ui-feasibility.md). The accepted PB2-D4
  Traffic slice (MIN-37) is merged into `main` at `528afb3` with typed
  query/detail/export, filters, live/pause/gap rules, bounded detail cache and
  a passing 100k-history benchmark. The PB2-D5 Devices/Gateway/Setup slice
  (MIN-36) is merged at `1d9dcb4` with real EngineBackend commands, one-time
  peer delivery/QR hygiene and native Rune pages; privileged live Gateway
  start/stop and physical-device validation remain external gates.

Detailed support boundaries are in [status](docs/status.md) and the
[release checklist](docs/release-checklist.md).

## Development

```bash
sh minimal/dev-run.sh start          # build and run the HTTP proxy
sh minimal/dev-install.sh            # build and install to ~/.local/bin
cargo test --manifest-path minimal/Cargo.toml
sh minimal/package.sh                # build a local release archive
sh minimal/rc-smoke-test.sh          # clean-install/HTTP/HTTPS/uninstall smoke
```

## Documentation

- [CLI reference and platform notes](minimal/README.md)
- [Profile lease, discovery and schema protocol](docs/profile-lease-protocol.md)
- [Gateway Beta](docs/gateway-beta.md)
- [Gateway compatibility, migration and rollback](docs/gateway-compatibility-migration.md)
- [Gateway community release notes](docs/gateway-release-notes.md), [open-source closure report](docs/status/2026-12-27-gateway-opensource-closure.md) and [dependency/license audit](docs/legal/gateway-dependency-audit.md) (unsigned community readiness; no new tag/Release; six license-text UNKNOWNs disclosed, not legal advice)
- [ADR-0020: open-source community distribution and Gateway Beta/RC decision](docs/adr/0020-open-source-community-and-gateway-beta.md)
- [Status and known limitations](docs/status.md)
- [Architecture decisions](docs/adr/README.md)
- [Native desktop shell (Rune, PB2-D3)](desktop/README.md), [shell contract](docs/desktop-shell-contract.md) and [ADR-0019](docs/adr/0019-rune-native-ui-feasibility.md)
- [Third-party and distribution notes](docs/legal/sing-box.md)

## License

ProxyBot is released under the [MIT License](LICENSE). Gateway Beta uses a
separately installed, unmodified GPL-3.0 `sing-box`; it is not bundled or
redistributed by ProxyBot. See [minimal/THIRD_PARTY.md](minimal/THIRD_PARTY.md)
and [docs/legal/sing-box.md](docs/legal/sing-box.md).
