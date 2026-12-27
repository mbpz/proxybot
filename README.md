# ProxyBot

**English** | [简体中文](README.zh-CN.md)

[![Minimal CLI CI](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml/badge.svg)](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest CLI release](https://img.shields.io/github/v/release/mbpz/proxybot?filter=minimal-v*&label=cli)](https://github.com/mbpz/proxybot/releases)

ProxyBot is a lightweight MITM traffic debugger for mobile and test devices.
One Rust binary provides an explicit HTTP proxy, a local web UI, a locally
generated CA, and an optional macOS Gateway Beta (Rust-native WireGuard-first;
explicit SingBox Beta compatibility uses a separately installed GPL-3.0
sing-box that is never bundled).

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
It has two explicitly selected backends:

- **SingBox (Beta compatibility)** — the unchanged default `gateway start`
  until the MIN-26 GA decision. Requires root, macOS TUN/pf and a separately
  installed, unmodified GPL-3.0 sing-box v1.14.4-compatible binary built with
  `-tags with_gvisor`; ProxyBot does not bundle or redistribute it. The default
  Release is **not** yet free of that prerequisite.
- **WireGuard (Release Candidate, opt-in)** — selected only with
  `--transport wireguard`; Rust-native and requires no root/TUN/pf/launchd or
  sing-box. The MIN-26 GA decision owns any default switch.

Both backends share one engine-owned host-wide exclusivity lease and never run
in parallel; switching keeps WireGuard peer state, device registry, legacy
Gateway state and SQLite history intact. `proxybot gateway doctor` renders a
typed compatibility report (root/TUN/pf, sing-box availability, version hints,
lease conflicts, WireGuard RC prerequisites and migration hints); unknown
checks are never reported as success.

```bash
# Terminal 1: normal HTTP proxy used by either Gateway backend
proxybot start

# SingBox Beta compatibility (default until MIN-26; root + external sing-box)
sudo proxybot gateway install-service --singbox /path/to/sing-box
sudo proxybot gateway start --transport singbox
proxybot gateway status

# WireGuard Release Candidate opt-in (no root/TUN/pf/sing-box)
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway doctor --transport wireguard
```

For SingBox, set the device Wi-Fi **gateway** to the Mac's LAN IP and turn the
HTTP proxy off. Stop and remove the service with `sudo proxybot gateway stop`
and `sudo proxybot gateway uninstall-service`.

Gateway is Beta. Neither backend decrypts UDP, QUIC or DNS; certificate-pinned
apps may fail; networking is not automatically reconfigured after Wi-Fi or IP
changes. Restore the device to automatic networking when the Gateway is not
running. See the [Gateway guide](docs/gateway-beta.md) and the
[compatibility/migration/rollback matrix](docs/gateway-compatibility-migration.md).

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

- **Latest release:** ProxyBot CLI **2.1.1** for macOS arm64/x64 and Windows
  x64. See [release notes](docs/status/2026-12-26-release-2.1.1.md).
- **HTTP proxy** is the supported Core mode. It only captures applications that
  honor the configured proxy; certificate-pinned apps may reject interception
  and can be added to the passthrough list.
- **Windows x64** provides the CLI, explicit HTTP proxy, web UI, rules, and HAR
  export. Physical-device acceptance is not complete; hosted CI is not a
  hardware validation claim.
- **Gateway Beta** is macOS only and has additional routing and compatibility
  limits. It is not covered by the Core HTTP-proxy support claim.
- **Signing:** published macOS archives are checksum-verified but not Developer
  ID signed or notarized. The next tag release workflow now requires Apple
  Developer ID/hardened-runtime/notarization credentials from CI secrets; no
  signed/notarized Gateway Release exists yet (the gate is BLOCKED without
  credentials). Gatekeeper behavior depends on how the archive is downloaded.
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
- [Gateway Release notes draft](docs/gateway-release-notes.md) and [dependency/license audit](docs/legal/gateway-dependency-audit.md) (unpublished readiness, not a signed release)
- [Status and known limitations](docs/status.md)
- [Architecture decisions](docs/adr/README.md)
- [Native desktop shell (Rune, PB2-D3)](desktop/README.md), [shell contract](docs/desktop-shell-contract.md) and [ADR-0019](docs/adr/0019-rune-native-ui-feasibility.md)
- [Third-party and distribution notes](docs/legal/sing-box.md)

## License

ProxyBot is released under the [MIT License](LICENSE). Gateway Beta uses a
separately installed, unmodified GPL-3.0 `sing-box`; it is not bundled or
redistributed by ProxyBot. See [minimal/THIRD_PARTY.md](minimal/THIRD_PARTY.md)
and [docs/legal/sing-box.md](docs/legal/sing-box.md).
