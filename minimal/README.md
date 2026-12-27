# ProxyBot minimal (CLI + local web UI)

The active lightweight ProxyBot implementation: **one binary**, a local web UI,
an explicit HTTP-proxy mode on macOS and Windows x64, and the optional macOS
Gateway Beta. **Source version is 2.2.0**, prepared for the upcoming
`minimal-v2.2.0` tag/CI publication (unsigned open-source community build;
includes the Rust WireGuard Gateway Release Candidate opt-in). The latest
**published** release remains **2.1.1** (GitHub Release `ProxyBot CLI v2.1.1`,
tag `minimal-v2.1.1` -> `5eba36e`; hosted CI `51889312128`, release run
`51890630390`, all 10 assets verified) until the supervisor creates the
`minimal-v2.2.0` tag and CI publishes it. Published 2.1.1 predates the Rust
WireGuard Gateway code. Historical 2.1.1 release notes and tags are unchanged;
see [`docs/status/2026-12-26-release-2.1.1.md`](../docs/status/2026-12-26-release-2.1.1.md)
and [`docs/gateway-release-notes.md`](../docs/gateway-release-notes.md).

For published 2.1.1, Windows x64 passed hosted CI tests, packaging, and
server/CA/HTTP smoke checks, but the physical Windows x64 lane (MIN-9) was
canceled because hardware is unavailable — not passed and not pending. Real
Mi 10 explicit-proxy 2.1.1 evidence exists (Chrome HTTPS with Android user CA;
MIUI limitation), not Gateway phone routing. Hosted clean macOS ARM64 VM run
`51904935024` additionally passed published install, real System-keychain trust,
HTTPS capture and product uninstall cleanup (**PASS=87/0**; disposable VM, not
a physical Mac). Gateway Beta is macOS only.

**Open-source community edition (ADR-0020, 2026-12-27):** ProxyBot is
distributed outside the Apple App Store as an **unsigned community** project.
Apple Developer ID signing, notarization, stapling and Gatekeeper verification
are no longer release blockers or claimed; artifacts are labeled unsigned / not
Developer ID signed / not notarized (the arm64 Rust linker may attach an ad-hoc
linker signature, which is not Apple signing). Gatekeeper may warn or block
depending on download path and host policy. The published **2.1.1** tag
(`5eba36e`) predates the Rust WireGuard Gateway implementation and contains only
the explicit HTTP proxy/legacy gateway code; build/install the current source or
use the upcoming unsigned community `minimal-v2.2.0` release when the supervisor publishes it.

```
phone --Wi-Fi HTTP proxy--> computer:8088 --> MITM / classification / SQLite / web UI
phone --Wi-Fi gateway-----> Mac TUN  --> SingBox Beta compatibility (macOS only)
phone --WireGuard---------> Rust WG  --> WireGuard Release Candidate opt-in (macOS only)
```

## Modes

| Mode | Status | Device setting | Admin |
| --- | --- | --- | --- |
| Explicit HTTP proxy | **Supported / default on macOS; Windows release + CI passed, physical-device lane Canceled (hardware unavailable; not passed)** | Wi-Fi HTTP proxy `<computer>:8088` | No |
| Gateway (Rust WireGuard-first; SingBox Beta compatibility) | **Beta / macOS only** | WireGuard RC opt-in (`--transport wireguard`); or Wi-Fi gateway for SingBox Beta compatibility | WireGuard: no; SingBox: root/TUN/pf |
| Passive sniff | Experimental / macOS only | none (same interface) | Yes (BPF) |
| Legacy pf `rdr` gateway | **Legacy / unsupported** | do not use | — |

The explicit proxy is the only Core capture mode. It covers apps that honour the
system proxy; apps with certificate pinning can still reject MITM.

## HTTP proxy (supported)

```bash
proxybot start
# Web UI: http://127.0.0.1:8899
```

- Set the device Wi-Fi HTTP proxy to `<computer LAN IP>:8088`.
- Install/trust the CA from `http://<computer LAN IP>:8090/`; iOS also needs
  Certificate Trust Settings.
- No pf, NAT, IP forwarding or admin rights.
- A stopped ProxyBot only affects proxied apps; the device can still browse.
- The data directory is a single-writer profile: `profile.lock` is held via an
  OS advisory lock and `profile.json` is atomically published non-sensitive
  discovery metadata (version, PID/start identity, profile hash, capabilities,
  schema generation, loopback UI URL/ports; never keys/tokens). A second
  `proxybot start` on the same profile fails non-zero before DB/CA/listener
  side effects, shows the occupied profile/UI URL and suggests a different
  `--data-dir`. Crash/SIGKILL recovery is automatic because the kernel releases
  the lock and stale discovery is safely replaced. Schema generation
  (`proxybot_schema_meta`, `generation`/`min_reader`/`max_writer`) is
  negotiated before any database write; newer incompatible or malformed schemas
  are rejected and failed migrations roll back. Published older binaries cannot
  retroactively enforce the negotiation. See
  [`docs/profile-lease-protocol.md`](../docs/profile-lease-protocol.md).

## Gateway Beta

Recommended only for testing. Gateway remains **Beta**; the MIN-26 decision
(ADR-0020) keeps WireGuard as **Release Candidate, opt-in** and keeps the
legacy default as **SingBox Beta compatibility** — no GA, default switch or
stable Gateway Release is claimed. Keep the device on automatic networking when
the gateway is not running; a failed gateway can leave the device without
internet. Physical iPhone/Android/desktop WireGuard matrix evidence is not
available (MIN-24 uncovered; recommended Canceled/non-blocking for community
Preview), so use the current source/local unsigned community build for Gateway
on macOS.

Prerequisites:

- Current source version **2.2.0** unsigned community build (prepared for
  upcoming `minimal-v2.2.0`; includes Rust WireGuard Gateway RC). Published
  2.1.1 predates the Gateway code; see Install/Local development and
  `docs/gateway-release-notes.md`.
- ProxyBot running as the normal user (default local proxy ports `8088/8089`).
- WireGuard RC opt-in: no root/TUN/pf/launchd/sing-box required.
- SingBox Beta compatibility: macOS root/TUN/pf + user-supplied sing-box
  v1.14.4-compatible built with `-tags with_gvisor` (not bundled; see
  `docs/legal/sing-box.md`).

```bash
# terminal 1 (normal user; same --data-dir/ports for both backends)
proxybot start --no-open

# terminal 2: WireGuard Release Candidate opt-in (no root/TUN/pf/sing-box)
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway status
proxybot gateway stop                # release daemon/lease/ports; restore device Wi-Fi automatic

# Fallback/rollback: explicit SingBox Beta compatibility (root + external sing-box)
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
sudo proxybot gateway stop
proxybot gateway doctor              # typed preflight, lease/state, rollback hints
```

Optional policies:

```bash
sudo proxybot gateway start --block-quic       # UDP/443 reject for fallback test
sudo proxybot gateway start --devices minimal/examples/devices.json
proxybot singbox-config --block-quic           # generate config only
```

Device setting: Wi-Fi **gateway** = Mac LAN IP, HTTP proxy off, DNS may stay on
the router.

What Gateway Beta does:

- TUN ingress, TLS SNI sniffing, TCP/443 → Hudsucker MITM.
- TCP/80 → transparent adapter → Hudsucker; HTTP/80 identity is unknown.
- UDP/DNS direct; optional UDP/443 blocking for QUIC fallback tests.
- Per-device source-IP routing with `--devices`; unregistered sources stay
  unknown rather than being assigned to a device.
- Supervisor lifecycle: exit code/signal/reason, startup mutex, stale/orphan
  recovery, log rotation.

What it does not do:

- UDP/QUIC/DNS decryption or full DNS policy.
- Exact TUN ingress-to-request connection correlation (`connection_id` is
  proxy-side diagnostic only).
- Automatic network reconfiguration on Wi-Fi/IP change; launchd manages explicit service lifecycle only and does not auto-repair network state (status reports stale and requires explicit restart).
- Stable physical device identity (`device_id` remains NULL; `confidence` is
  `inferred` for static metadata), exact ingress `connection_id`, and multiple
  devices behind one source IP/NAT (adapter deferred in ADR-0013).

Full guide: [`docs/gateway-beta.md`](../docs/gateway-beta.md).
Status: [`docs/status.md`](../docs/status.md).

## Install

### macOS

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
```

Other options:

```bash
sh minimal/install.sh
PROXYBOT_VERSION=2.1.1 sh minimal/install.sh   # currently published; 2.2.0 becomes usable after minimal-v2.2.0 publication
PROXYBOT_LOCAL_BINARY=<release-binary> sh minimal/install.sh
PROXYBOT_PREFIX=/usr/local/bin sh minimal/install.sh
```

The script downloads the matching macOS archive, verifies SHA-256, and installs
`proxybot` (default `~/.local/bin`). No Rust/Node/Python toolchain required.
Published 2.1.1 assets are unsigned/unnotarized community artifacts (explicit
HTTP proxy; they predate the Rust WireGuard Gateway code). The upcoming
`minimal-v2.2.0` release (source version 2.2.0, prepared here) is an unsigned
community build that includes the Rust WireGuard Gateway RC; tag/CI publication
is a supervisor action. Gatekeeper may warn or block depending on download
path/policy; do not disable Gatekeeper.

For the current Gateway RC from source 2.2.0 (unsigned community build):

```bash
sh minimal/package.sh
ls minimal/dist/proxybot-min-*-apple-darwin.tar.gz.sha256
(cd minimal/dist && shasum -a 256 -c proxybot-min-*-apple-darwin.tar.gz.sha256)
PROXYBOT_LOCAL_ARCHIVE="$PWD/minimal/dist/$(ls minimal/dist | grep 'proxybot-min-.*\.tar\.gz$' | head -1)" \
  PROXYBOT_PREFIX="$HOME/.local/bin" sh minimal/install.sh
proxybot --version                     # source build: proxybot 2.2.0
```

The local archive contains `proxybot`, `LICENSE`, `THIRD_PARTY.md`, inventory,
SBOM, license texts and `uninstall.sh`; no sing-box/GPL binary. It is an
unsigned community artifact: no Developer ID/notarization/Gatekeeper claim; the
arm64 linker may attach an ad-hoc signature (not Apple signing).

### Windows x64

The published 2.1.1 CLI release includes
`proxybot-min-x86_64-pc-windows-msvc.zip` and its `.sha256` file; the upcoming
`minimal-v2.2.0` release will build the same Windows x64 package from version
2.2.0 (unsigned community, no Authenticode claim). Hosted CI on
`windows-latest` passed tests, archive/checksum checks, web UI/CA startup and
explicit HTTP proxy capture; the physical Windows x64 lane (MIN-9) is canceled
because hardware is unavailable — not passed and not pending. In PowerShell,
verify the archive, extract it, and run the binary:

```powershell
$zip = 'proxybot-min-x86_64-pc-windows-msvc.zip'
$expected = (Get-Content "$zip.sha256").Split(' ')[0]
$actual = (Get-FileHash -Algorithm SHA256 $zip).Hash
if ($expected -ne $actual) { throw 'ProxyBot checksum mismatch' }
Expand-Archive $zip -DestinationPath "$env:LOCALAPPDATA\Programs\ProxyBot" -Force
& "$env:LOCALAPPDATA\Programs\ProxyBot\proxybot.exe" start
```

Set the device proxy to the LAN address printed by ProxyBot. If the selected
address is a VPN or another network, pass `--lan-ip <IPv4 address>`. The web UI
is on `127.0.0.1:8899`, the device CA page on `<LAN IP>:8090`, and data is kept
in `%LOCALAPPDATA%\ProxyBot`. Allow the Windows Firewall prompt for private
networks so the test device can reach ports 8088 and 8090. The Windows build
implements explicit HTTP proxy capture; gateway, sniff, self-update and
self-uninstall remain macOS-only. Before a Windows support claim, test the
device proxy, CA page download/trust, HTTPS capture, firewall prompt and
uninstall path on a physical machine; hosted CI is not device acceptance.

### Local development

```bash
sh minimal/dev-run.sh start
sh minimal/dev-install.sh
sh minimal/package.sh
```

`dev-run.sh` and `dev-install.sh` reuse `.cache-cargo` and build offline when
possible. On Windows, run `./minimal/package.ps1` to create the ZIP and checksum.
Releases use `.github/workflows/minimal-release.yml`.

## Use

```bash
proxybot start                 # HTTP proxy + web UI
proxybot gateway start         # Gateway Beta (root; sing-box required)
proxybot gateway status
proxybot gateway stop
proxybot singbox-config --help
proxybot rules show
proxybot uninstall [--purge] [--yes]
proxybot update [--version X]
proxybot list
```

Web UI:

- **Live** — request list, app/host/method/status filters shared by list and
  live updates, cursor-based "Load older", detail, full-window HAR export with
  explicit scope/count/body-truncation metadata including exact-host export,
  identity-source badges.
- **WebSocket** — frames grouped by host.
- **TLS** — SNI attempts and interception/passthrough state, runtime passthrough
  path, and possible-cause hints for TLS errors (one alert is not proof of
  certificate pinning).
- **Setup** — HTTP proxy instructions, Gateway Beta status, CA page, QR code.
- **Rules** — editable YAML app classification.

## Identity fields

Gateway requests carry:

| Field | Meaning |
| --- | --- |
| `source_type` | `local_proxy` or `gateway` |
| `client_ip` | trusted source IP when metadata exists; otherwise NULL |
| `peer_ip` | actual Hudsucker TCP peer (`127.0.0.1` for gateway) |
| `device_id` | NULL until a stable device registry exists |
| `connection_id` | proxy-side diagnostic connection key |
| `identity_source` | `tun_source_ip`, `device_port`, or `unknown` |
| `confidence` | `confirmed`, `inferred`, or `unknown` |

`confidence=inferred` is deliberate: static per-device metadata proves the
configured route mapping, not a per-connection ingress observation. Unknown
identity is a valid state and is never guessed from `Host`, `User-Agent` or
client-supplied headers. SNI, gateway source and identity metadata are scoped
to the CONNECT connection that supplied them and are never reused by a later
connection with the same client address.

## Certificate pinning

HTTPS interception can fail for certificate-pinned apps or when the ProxyBot CA
is not trusted on the device. `CertificateUnknown` or an unexpected handshake
EOF is a clue, not proof of pinning: first confirm the CA is installed and fully
trusted and test an unpinned site. For a host that still rejects the CA, add its
suffix to the passthrough file shown in the TLS dashboard
(`<runtime data dir>/rules/passthrough.txt`):

- macOS default: `~/Library/Application Support/ProxyBot/rules/passthrough.txt`
- Windows default: `%LOCALAPPDATA%\ProxyBot\rules\passthrough.txt`
- custom `--data-dir`: `<dir>/rules/passthrough.txt`

Passthrough hosts keep working without decryption; their bodies remain
encrypted.

## Legacy PF gateway

`proxybot start --gateway` and `proxybot gateway install|uninstall` are the old
pf `rdr`/NAT research path. They are **legacy and unsupported**; use
`proxybot gateway start` instead. They remain only for cleanup/diagnostics.

## Experimental tools

```bash
sudo proxybot sniff --device <unused IP> --duration 30   # metadata only
sudo proxybot tun-probe --duration 60                    # TUN ingress probe
```

Sniffing sees only packets reaching the Mac and cannot decrypt TLS; ECH/DoH can
hide SNI/DNS.

## Uninstall / update

```bash
proxybot uninstall          # prompts for data and trusted CA removal
proxybot uninstall --purge  # also remove database/rules/CA files (CA trust prompts)
proxybot uninstall --yes    # remove data and trusted CA without prompting
proxybot update             # download + checksum-verify + replace this binary
```

`uninstall` prompts before deleting user data and only deletes trusted CA
certificates whose SHA-1 fingerprint matches the CA file from the data directory.
`--purge --yes` is destructive and non-interactive. System-keychain deletion may
require sudo; iPhone profiles/trust are always manual.

## Licensing and distribution

ProxyBot itself is MIT. The Gateway Beta does not bundle, redistribute or modify
sing-box, which is GPL-3.0 and supplied separately by the operator (tested
baseline v1.14.4; exact version/revision/build tags are documented, not enforced
at runtime—gateway startup checks the binary path and runs `sing-box check`).

ProxyBot is an open-source community edition distributed outside the Apple App
Store (ADR-0020, 2026-12-27). Published 2.0.0/2.1.1 and the upcoming 2.2.0
community macOS archives are checksum-verified **unsigned community artifacts** — no Developer
ID signing, no notarization, no stapling and no Gatekeeper verification is
required or claimed. On arm64 the Rust linker may attach an ad-hoc linker
signature (`adhoc,linker-signed`), which is not Apple signing/notarization/
Gatekeeper acceptance. The release workflow references no Apple credentials or
secrets and emits unsigned-community status reports; the release manifest
rejects forged signed/notarized claims. Gatekeeper behavior depends on download
path, quarantine attributes and host/MDM policy; no clean external-Mac
Gatekeeper acceptance is claimed, and do not disable Gatekeeper. Release
archives include the generated dependency inventory, CycloneDX SBOM and
collected third-party license texts; see `THIRD_PARTY.md` and
`docs/legal/gateway-dependency-audit.md` (six `UNKNOWN` license-text crates are
disclosed; engineering bundle, not legal advice/clearance). Qualified license
review remains recommended before bundling/modifying/commercial GPL
distribution. See [`docs/legal/sing-box.md`](../docs/legal/sing-box.md),
[ADR-0014](../docs/adr/0014-distribution-licensing-and-macos-signing.md) and
[ADR-0020](../docs/adr/0020-open-source-community-and-gateway-beta.md).

## Status and release

- [`docs/status.md`](../docs/status.md) — verified/unsupported behavior.
- [`docs/profile-lease-protocol.md`](../docs/profile-lease-protocol.md) — profile single-writer lease, discovery and schema negotiation.
- [`docs/release-checklist.md`](../docs/release-checklist.md) — release gates.
- [`docs/adr/`](../docs/adr/README.md) — binding decisions.
