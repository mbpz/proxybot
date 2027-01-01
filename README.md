<p align="center">
  <img src="brand/ProxyBot.svg" width="104" height="104" alt="ProxyBot logo">
</p>

# ProxyBot

**English** | [简体中文](README.zh-CN.md)

[![Minimal CLI CI](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml/badge.svg)](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest CLI release](https://img.shields.io/github/v/release/mbpz/proxybot?filter=minimal-v*&label=cli)](https://github.com/mbpz/proxybot/releases)

ProxyBot is a lightweight MITM traffic debugger for mobile and test devices.
The Rust CLI provides an explicit HTTP proxy, a local web UI, a locally
generated CA, SQLite history, rules, capture exports, and an optional macOS
Gateway Beta. Gateway offers a Rust-native WireGuard Release Candidate
(opt-in) and the default/fallback SingBox Beta compatibility backend, which
uses a separately installed GPL-3.0 sing-box that is never bundled.

A separate Rune-based native desktop client shares `proxybot-core` and
`proxybot-engine` with the CLI. ProxyBot is an open-source community edition
outside the Apple App Store; community macOS artifacts are unsigned, not
Developer ID signed and not notarized (ADR-0020).

**Release status:** **ProxyBot CLI 2.3.1** is published at
[`minimal-v2.3.1`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1)
and **ProxyBot Desktop 0.0.2 Preview 3** is published as an unsigned prerelease
at [`desktop-v0.0.2-preview.3`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3).
Both tags point at commit `8b198bfe64dd522fab857a9bf60aa1d65d67a693`; GitHub
Actions runs `53118834055` and `53118833962` succeeded. Desktop bundles the
same-commit Lite 2.3.1 Gateway sidecar. The public Releases contain only four
installation archives in total (three Lite, one Desktop); exact checksums and
verification evidence are in the
[release report](docs/release-2.3.1-preview3.md). Both are unsigned open-source
community builds outside the App Store; no Apple Developer ID signing,
notarization or Gatekeeper acceptance is claimed. The published 2.3.0 and
Preview 2 tags remain immutable.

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
- **Gateway Beta** — macOS-only transparent Gateway. Ordinary Wi-Fi-only gateway
  mode is the transparent SingBox/TUN/pf path (on tested Xiaomi/MIUI Android 13:
  Wi-Fi details → IP settings → Static with an unused same-subnet phone IP,
  Router/Gateway = Mac LAN IP, DNS = the router/DHCP value, HTTP proxy = Off and
  VPN = Off; restore DHCP/Automatic after testing). It requires root/TUN/pf and
  a separately installed GPL-3.0 sing-box (not bundled). WireGuard is an explicit advanced/developer VPN
  opt-in (not Wi-Fi-only): the phone must run a WireGuard client with imported
  config/QR and an active VPN tunnel. The 2.3.1 M1 foundations publish
  per-class L3/L4 observations and payload-free flow evidence; HTTP/HTTPS/WSS
  cleartext remains conditional on user-CA trust and no pinning. See
  [Gateway Beta](docs/gateway-beta.md).
- **Native desktop Preview** — a Rune-based pure Rust macOS arm64 client with
  Traffic, Devices, Gateway and Setup pages over the shared engine, plus an
  in-app Chinese **使用指南/开始使用** entry with a public CA QR code
  (backend-bound `ca_page_url`: scan → open page → download `ca.crt` → manual
  install). Ordinary HTTP proxy and Wi-Fi-only gateway onboarding use phone
  Wi-Fi settings only; no WireGuard client/VPN is required for normal users.
  Ordinary gateway means SingBox transparent gateway only (macOS root/TUN/pf +
  external GPL-3.0 sing-box; Desktop does not self-elevate); WireGuard is an
  explicit advanced/developer opt-in. The community build is unsigned; Windows
  x64 is compile-only. Preview 3 uses the shared product profile/CA/history/rules
  so switching between Desktop and Lite does not require reinstalling the CA.

## Install

**macOS** — download the matching package from the
[`minimal-v2.3.1` release](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1):
`proxybot-min-aarch64-apple-darwin.tar.gz` for Apple Silicon or
`proxybot-min-x86_64-apple-darwin.tar.gz` for Intel, extract it, then run:

```bash
tar -xzf proxybot-min-aarch64-apple-darwin.tar.gz
./proxybot --version
./proxybot start
```

GitHub Actions verifies the package internally before publication. The public
Release intentionally contains only installation archives; checksums, manifest,
SBOM, license reports and signing reports remain CI verification artifacts.

Source builds remain available through `sh minimal/package.sh`; historical
`2.1.1` assets remain unchanged and predate Gateway.

These are **unsigned community** artifacts: no Developer ID signing,
notarization, stapling or Gatekeeper verification is required or claimed. The
arm64 Rust linker may attach an ad-hoc linker signature (not Apple signing);
Gatekeeper may warn or block depending on download path/policy — do not disable
Gatekeeper. See [Gateway community release notes](docs/gateway-release-notes.md).

**Windows x64** — download the ZIP from the
[`minimal-v2.3.1` release](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1),
extract it, and run `proxybot.exe start`. See the
[Windows instructions](minimal/README.md#windows-x64) for the exact PowerShell
commands.

**Desktop Preview (macOS arm64)** — the unsigned
[`desktop-v0.0.2-preview.3`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3)
community Preview is published as a GitHub prerelease. It is not Developer ID
signed or notarized (it has only an ad-hoc integrity signature), bundles the
same-commit Lite 2.3.1 Gateway sidecar, and is not a Desktop stable release; see the
[Desktop release notes](docs/desktop-release-notes.md) and
[desktop/README.md](desktop/README.md) for verification, installation and
current platform limits.

Desktop Setup/使用指南 shows a **public CA QR code** only from the backend-bound
public CA page URL (`ca_page_url`, `http://<LAN>:<ca_port>/`): scan → open page
→ tap download for `ca.crt` → manual install; it never encodes a direct
`/ca.crt` link or private keys. Ordinary HTTP proxy and ordinary gateway
onboarding use phone Wi-Fi settings only; normal users do not need a WireGuard
client or VPN. The ordinary Wi-Fi-only gateway is SingBox transparent gateway
only (macOS root/TUN/pf + operator-installed external GPL-3.0 sing-box;
ProxyBot does not bundle it and Desktop does not self-elevate) and falls back to
explicit HTTP proxy when unavailable/unknown; WireGuard is an explicit
advanced/developer opt-in requiring a WireGuard client/config/VPN.

Desktop Gateway cards also show the same-source read-only engine
`compatibility_doctor` (`singbox` ordinary Wi-Fi-only card and `wireguard`
advanced card): overall and per-check `INFO/OK/WARN/UNKNOWN/BLOCKED` statuses
from the typed bridge, with honest failures and HTTP-proxy fallback. Blocked,
warning, unknown, missing or failed doctor results are never shown as ready/OK;
the query only stats/probes and never starts/stops, elevates or prints secrets
(MIN-69).

## Quick start

Desktop and Lite are independent editions. Pick **one**; either one provides
both ordinary modes, and neither requires the other to be installed.

| Edition | Current download | Host support |
| --- | --- | --- |
| **Lite** | [`minimal-v2.3.1`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1) | macOS arm64/x64 and Windows x64 |
| **Desktop** | [`desktop-v0.0.2-preview.3`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3) | macOS arm64 unsigned Preview; includes its engine and Gateway sidecar |

### Use it in four steps

1. **Start the host.** Keep it on the same Wi-Fi/LAN as the client. Lite HTTP
   proxy is `proxybot start`; Desktop uses its Traffic/proxy controls. Ordinary
   Gateway currently needs a macOS host with administrator/TUN/pf support and an
   external GPL-3.0 `sing-box`; start it from Desktop **Gateway** or Lite
   `gateway start`. Read the Host IP and proxy port (`8088`) from the app.
2. **Download and trust the CA on the client.** Open
   `http://<Host IP>:8090/`, download the public `proxybot-ca.crt`, and trust it
   in the client OS. Never copy `ca.key`.
3. **Choose one client mode.**

   | Mode | Client configuration |
   | --- | --- |
   | **HTTP proxy** | Set proxy to `<Host IP>:8088`; leave IP, gateway and DNS automatic. |
   | **Wi-Fi-only Gateway** | Use an unused same-subnet static IP, set Router/Gateway to `<Host IP>` and DNS to the router DNS, turn proxy/VPN off, then restore DHCP after testing. |

4. **Verify and restore.** Open `https://example.com`; a trusted, non-pinned app
   should appear in Traffic. Stop the host proxy/Gateway, turn the client proxy
   off or restore DHCP/Automatic, and remove the test CA when finished.

**OS-specific manual:** the [User Manual](docs/manual.md) gives separate core
steps for **Android, iOS, Windows, macOS and Linux** under both **HTTP proxy**
and **Gateway**. The tested device installs no ProxyBot app or VPN client.
Linux distributions do not share one universal Wi-Fi/CA UI, so that section
identifies GNOME/KDE and system/browser certificate handling explicitly.

## Web UI

- **Live** — inspect requests, filter by app, host, path, method, status, or
  source, and open decrypted request/response details.
- **WebSocket** — browse captured frames grouped by host.
- **TLS** — see intercepted SNI attempts, passthrough state, and troubleshooting
  hints for handshake failures.
- **Rules** — edit app classification rules; changes reload immediately.
- **Setup** — public CA QR (scan → public CA page → download `ca.crt` → manual install/trust), Wi-Fi-only HTTP proxy / transparent SingBox Gateway guidance with read-only availability checks, and an advanced/developer WireGuard VPN opt-in (not Wi-Fi-only).

## Gateway Beta (macOS)

Gateway is the macOS Beta feature for devices that cannot use an HTTP proxy.
Per [ADR-0021](docs/adr/0021-wifi-only-gateway-and-ca-onboarding.md), ordinary
**Wi-Fi-only** gateway mode is **only** the transparent SingBox/TUN/pf path:
on tested Xiaomi/MIUI Android 13, open Wi-Fi details → **IP settings → Static**,
enter an unused same-subnet phone IP, set **Router/Gateway** to the Mac's
reachable LAN IPv4, set **DNS** to the value previously issued by the
router/DHCP, and set **HTTP proxy = Off** and **VPN = Off** (other Android menus
may differ). Phone-side setup needs no root/ADB and no router change. After
testing, switch IP settings back to **DHCP/Automatic**, restore Wi-Fi to
automatic when the Gateway is not running, and confirm networking recovers.
The explicit HTTP proxy needs only a manual HTTP proxy and keeps
DHCP/Automatic. It requires macOS **root/TUN/pf** and a
separately installed, unmodified **GPL-3.0 sing-box** built with
`-tags with_gvisor` (ProxyBot does not bundle or redistribute it and does not
self-elevate). Run `proxybot gateway doctor` first; blocked/warning/unknown
checks are never "ready". If the phone cannot set a Wi-Fi gateway or the Mac
prerequisites are unavailable, use the explicit HTTP proxy.

**Advanced/developer only — WireGuard VPN opt-in (NOT Wi-Fi-only):** WireGuard
is a VPN protocol. The phone must run a WireGuard client, import a one-time
peer config/QR, and enable a VPN tunnel; setting only Wi-Fi Router/Gateway or
HTTP proxy fields cannot establish it. It is kept outside ordinary onboarding
and selected only with `--transport wireguard` (no root/TUN/pf/launchd/sing-box).

The default `gateway start` remains the transparent SingBox/TUN/pf path
(Beta), with explicit `--transport singbox` fallback/rollback; no GA/default
switch is claimed (ADR-0020). Both backends share one engine-owned host-wide
lease and never run in parallel; switching keeps WireGuard peer state, device
registry, legacy Gateway state and SQLite history intact. `proxybot gateway
doctor` renders a typed compatibility report (root/TUN/pf, external sing-box
availability, version hints, lease conflicts, WireGuard prerequisites and
migration hints); unknown checks are never reported as success. Physical
iPhone/Android/desktop WireGuard matrix evidence remains uncovered (MIN-24);
under community Preview scope it is recommended Canceled/non-blocking, not
claimed as physical acceptance.

```bash
# Terminal 1: normal HTTP proxy used as the local capture proxy
proxybot start --no-open

# Ordinary Wi-Fi-only transparent gateway (root + operator-supplied sing-box)
proxybot gateway doctor
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
proxybot gateway status
sudo proxybot gateway stop          # restore pf/forwarding/Wi-Fi automatic

# Advanced/developer WireGuard VPN opt-in (NOT Wi-Fi-only; WireGuard client/VPN required)
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway status
proxybot gateway stop
```

Public CA onboarding is unified: scan the Setup QR → public CA page
(`http://<LAN IP>:8090/`) → Download CA certificate → manually install and
trust `ca.crt` (iOS profile + Certificate Trust Settings; Android user CA under
Trusted credentials → User). Never share `ca.key`, private keys or peer
  configs/QRs. Source version **2.3.1** includes per-class L3/L4 observation,
  payload-free flow evidence and the shared Lite/Desktop profile inputs;
  historical 2.2.0 and earlier remain immutable.

Gateway is Beta. Neither backend decrypts UDP, QUIC or DNS; certificate-pinned
apps may fail; networking is not automatically reconfigured after Wi-Fi or IP
changes. See the [Gateway guide](docs/gateway-beta.md),
[compatibility/migration/rollback matrix](docs/gateway-compatibility-migration.md)
and [community release notes](docs/gateway-release-notes.md).

## Commands

| Command | Purpose |
| --- | --- |
| `proxybot start` | Start the explicit HTTP proxy and web UI. Supports `--no-open`, `--lan-ip`, `--proxy-port`, `--web-port`, `--ca-port`, and `--data-dir`. |
| `proxybot gateway start \| stop \| status` | Manage the macOS Gateway Beta (ordinary Wi-Fi-only transparent SingBox/TUN/pf; `--transport wireguard` selects the advanced/developer VPN opt-in, not Wi-Fi-only). |
| `proxybot gateway doctor` | Typed read-only compatibility preflight (selection, lease, root/TUN/pf, external sing-box availability, WireGuard prerequisites, migration hints). |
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

This is the **shared product profile for both Lite and Desktop**. The data
directory is a single-writer profile containing `ca.key`, `ca.pem`,
`history.sqlite`, canonical shared rules `rules/apps.yaml`,
`rules/passthrough.txt`, shared Gateway/WireGuard state, and the runtime
control files `profile.lock` and `profile.json`. Desktop uses the same default
directory and does not have a separate product profile. Stop one client and
start the other to switch; the same CA, history and rules are reused and the
phone does not need to reinstall the CA. Both clients report the active profile
path and public CA SHA-256 fingerprint (Lite CLI prints `CA SHA-256`; Desktop
Setup shows `profile path=... · CA SHA-256=...`).

Lite can still use `--data-dir <dir>` or `PROXYBOT_DATA_DIR`; Desktop can use
`PB2_DATA_DIR` or `PROXYBOT_DATA_DIR` for explicitly isolated test/development
profiles. One OS lock guarantees exclusive single-writer ownership: concurrent
Lite/Desktop start leaves one owner and the other fails with a clear busy
message (owner client, version, and for Lite its UI URL) without opening
SQLite/CA/listeners. There is no simultaneous read-only attach or automatic
ownership takeover; use a different isolated directory for parallel instances.
The OS lock is authoritative and is released on normal exit or crash.
Schema generation/read-write compatibility is negotiated before any database
write. Old isolated profiles are never imported/merged or trusted
automatically, and `ca.key` is never copied. Lite `uninstall` keeps profile
data by default; `--purge` is explicit and refuses while a Lite/Desktop owner
still holds the profile. Desktop uninstall removes only `ProxyBot.app`. See
[shared profile, CA, migration and uninstall policy](docs/profile-sharing.md)
and [profile lease, discovery and schema protocol](docs/profile-lease-protocol.md).
Never share `ca.key`, captured payloads, or access tokens.

CA trust is stored outside the data directory (macOS Keychain, iOS profile, or
Android user trust). On Android, user-CA trust is client-specific and some
browsers/system tools/pinned apps may still warn or fail; see
**Android HTTPS / user CA notes** above. On macOS, `proxybot uninstall --purge
--yes` removes the verified ProxyBot CA from matching keychains, but profiles
and trust settings on phones must be removed manually. System Keychain removal
may require `sudo`.

## Status and limitations

- **Latest published CLI release:** **2.3.1** for macOS arm64/x64 and Windows
  x64 ([release](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1),
  [notes](docs/gateway-release-notes.md)). It is an unsigned community build
  with M1 per-class flow evidence, the shared Lite/Desktop profile and the
  Rust WireGuard Gateway RC opt-in; historical 2.2.0 and earlier remain
  immutable. Gateway stays Beta with legacy SingBox Beta as the
  default/fallback; the physical WireGuard matrix is incomplete and no Apple
  signing/notarization/Gatekeeper acceptance is claimed. See
  [Gateway community release notes](docs/gateway-release-notes.md) and
  [changelog](minimal/CHANGELOG.md).
- **HTTP proxy** is the supported Core mode. It only captures applications that
  honor the configured proxy; certificate-pinned apps may reject interception
  and can be added to the passthrough list.
- **Windows x64** provides the CLI, explicit HTTP proxy, web UI, rules, and HAR
  export. Physical-device acceptance is not complete; hosted CI is not a
  hardware validation claim.
- **Gateway Beta** is macOS only and has additional routing and compatibility
  limits. It is not covered by the Core HTTP-proxy support claim.
- **Signing/distribution:** open-source community edition outside the App Store
  (ADR-0020). Community macOS artifacts are **unsigned / not Developer ID signed
  / not notarized**; the release workflow requires no Apple credentials and performs no
  Developer ID or ad-hoc signing step or notarization/Gatekeeper verification
  (arm64 linker ad-hoc signature may exist as toolchain behavior; not Apple
  signing). Gatekeeper may warn or block depending on download path/policy. No
  Apple-signed/notarized/Gatekeeper-verified release is claimed.
- **Native desktop (Rune):** the pure Rust client uses the shared
  `proxybot-engine`/`proxybot-core`, with Traffic, Devices, Gateway and Setup
  pages, typed Tokio bridge, and bounded caching. Rune stays out of
  `minimal/`, core and engine. An unsigned open-source community Preview for
  macOS arm64 is published as
  [`desktop-v0.0.2-preview.3`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3),
  bundling the Lite 2.3.1 sidecar;
  Windows x64 is
  compile-only. Signed/notarized stable distribution, physical OS
  input/accessibility validation and privileged Gateway validation are not
  claimed. See [desktop/README.md](desktop/README.md),
  [Desktop release notes](docs/desktop-release-notes.md),
  [shell contract](docs/desktop-shell-contract.md) and
  [Traffic contract](docs/desktop-traffic-contract.md).

Detailed support boundaries are in [status](docs/status.md) and the
[release checklist](docs/release-checklist.md).

## Roadmap

The roadmap describes delivered scope and likely next work. It is not a dated
release commitment; support and evidence boundaries remain authoritative in
[status](docs/status.md).

| Area | Current state | Next / exploring |
| --- | --- | --- |
| Core CLI and Web UI | Rust MITM proxy, live UI, SQLite history, WebSocket/TLS diagnostics, rules, HAR export, and Copy as cURL on macOS. `minimal-v2.3.1` is published as an unsigned community release and passed the owner-attested T14 final recovery gate. | Maintenance and fixes from release feedback. No incompatible protocol change is planned. |
| Gateway (macOS Beta) | Rust-native WireGuard Release Candidate is opt-in; SingBox Beta compatibility remains the default and explicit fallback. Both share one host-wide backend lease. M1 adds per-class TUN/native-WireGuard L3/L4 observations, payload-free flow evidence, IPv4/IPv6 forwarding proofs and conditional-cleartext boundaries. | Gateway GA or a default switch is only a future candidate: physical iPhone/Android/desktop WireGuard evidence, long-running soak/security results and privileged validation are still required. No GA date is committed. |
| Native desktop (Rune) | macOS arm64 unsigned community [`desktop-v0.0.2-preview.3`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3) is published with an ad-hoc integrity signature, bundled Lite 2.3.1 Gateway sidecar, shared profile/CA/history/rules and in-app usage guide. Windows x64 is compile-only. | Harden the Preview from user feedback; Windows runtime/packaging, signed stable distribution and physical OS input/accessibility validation remain future work. |
| Shared engine and local service | Lite and Desktop share one default product profile/CA/history/rules (`~/Library/Application Support/ProxyBot`, `%LOCALAPPDATA%\ProxyBot`) and `proxybot-core`/`proxybot-engine`; one client owns the profile at a time through an OS lock, with v2 discovery (client + public CA fingerprint), sequential switching and explicit isolated `data-dir` overrides. The Preview embeds the engine in-process. | Explore an authenticated local engine service so Lite and Desktop can attach simultaneously. This is a later v0.2 candidate and is not scheduled. |
| Capture extensibility | Current capture, rules, passthrough, export and diagnostics are the supported toolset. | Rule actions, rewrite, mock, replay and addon hooks remain backlog candidates after Gateway work. |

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
- [Gateway community release notes](docs/gateway-release-notes.md), [open-source closure report](docs/status/2026-12-27-gateway-opensource-closure.md) and [dependency/license audit](docs/legal/gateway-dependency-audit.md) (Beta/RC release boundaries; disclosed license-text unknowns, not legal advice)
- [ADR-0020: open-source community distribution and Gateway Beta/RC decision](docs/adr/0020-open-source-community-and-gateway-beta.md)
- [Status and known limitations](docs/status.md)
- [Architecture decisions](docs/adr/README.md)
- [Native desktop Preview (Rune)](desktop/README.md), [Desktop release notes](docs/desktop-release-notes.md), [shell contract](docs/desktop-shell-contract.md) and [ADR-0019](docs/adr/0019-rune-native-ui-feasibility.md)
- [Third-party and distribution notes](docs/legal/sing-box.md)

## License

ProxyBot is released under the [MIT License](LICENSE). Gateway Beta uses a
separately installed, unmodified GPL-3.0 `sing-box`; it is not bundled or
redistributed by ProxyBot. See [minimal/THIRD_PARTY.md](minimal/THIRD_PARTY.md)
and [docs/legal/sing-box.md](docs/legal/sing-box.md).
