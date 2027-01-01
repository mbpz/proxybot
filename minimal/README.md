# ProxyBot minimal (CLI + local web UI)

The active lightweight ProxyBot implementation: **one binary**, a local web UI,
an explicit HTTP-proxy mode on macOS and Windows x64, and the optional macOS
Gateway Beta. **This source is prepared for release 2.3.1** as
`minimal-v2.3.1` (GitHub Release `ProxyBot CLI v2.3.1`; unsigned open-source
community build; includes the M1 per-class TUN/native-WireGuard L3/L4
observation, payload-free flow evidence, shared Lite/Desktop profile inputs,
the Rust WireGuard Gateway RC opt-in and the simplified beginner onboarding).
Publication is performed only by the annotated tag and GitHub Actions release
workflow. The published
release assets include macOS arm64/x64 archives, Windows x64 ZIP, `install.sh`/
`uninstall.sh`, `.sha256` files, `release-manifest.json` and unsigned community
signing reports. Historical **2.2.0** and **2.1.1** (`minimal-v2.1.1` -> `5eba36e`)
remain unchanged; 2.1.1 predates the Rust WireGuard Gateway code. The
previously published 2.3.0 assets remain immutable. See
[`docs/status/2026-12-26-release-2.1.1.md`](../docs/status/2026-12-26-release-2.1.1.md)
and [`docs/gateway-release-notes.md`](../docs/gateway-release-notes.md).

Historical 2.1.1 hosted CI (`51889312128`, release run `51890630390`) verified
Windows x64 tests/packaging/server/CA/HTTP smoke checks, but the physical
Windows x64 lane (MIN-9) was canceled because hardware is unavailable — not
passed and not pending. Real Mi 10 explicit-proxy 2.1.1 evidence exists
(Chrome HTTPS with Android user CA; MIUI limitation), not Gateway phone routing.
Hosted clean macOS ARM64 VM run `51904935024` additionally passed historical
2.1.1 install, System-keychain trust, HTTPS capture and product uninstall
cleanup (**PASS=87/0**; disposable VM, not a physical Mac). Gateway Beta is
macOS only.

**Open-source community edition (ADR-0020, 2026-12-27):** ProxyBot is
distributed outside the Apple App Store as an **unsigned community** project.
Apple Developer ID signing, notarization, stapling and Gatekeeper verification
are no longer release blockers or claimed; artifacts are labeled unsigned / not
Developer ID signed / not notarized (the arm64 Rust linker may attach an ad-hoc
linker signature, which is not Apple signing). Gatekeeper may warn or block
depending on download path and host policy. The published **2.3.1** release (`minimal-v2.3.1`) includes the M1
flow-evidence/shared-profile foundations and Rust WireGuard Gateway RC opt-in;
historical **2.1.1** (`5eba36e`) predates the Rust WireGuard
Gateway implementation and contains only the explicit HTTP proxy/legacy gateway
code. Both are unsigned community artifacts (no Apple signing/notarization/
Gatekeeper claim).

```
phone --Wi-Fi HTTP proxy--> computer:8088 --> MITM / classification / SQLite / web UI
phone --Wi-Fi gateway-----> Mac TUN  --> Wi-Fi-only Gateway Beta (macOS; transparent SingBox/TUN/pf)
Advanced/developer opt-in only (NOT Wi-Fi-only):
phone --WireGuard VPN-----> Rust WG  --> WireGuard VPN (requires WireGuard client/config/VPN on phone)
```

## Modes

| Mode | Status | Device setting | Admin |
| --- | --- | --- | --- |
| Explicit HTTP proxy | **Supported / default on macOS; Windows release + CI passed, physical-device lane Canceled (hardware unavailable; not passed)** | Wi-Fi HTTP proxy `<computer>:8088` | No |
| Wi-Fi-only Gateway (transparent SingBox/TUN/pf) | **Beta / macOS only** | Tested Xiaomi/MIUI Android 13: Wi-Fi details → IP settings → Static, same-subnet phone IP, Router/Gateway = Mac LAN IP, DNS = router/DHCP value, HTTP proxy = Off, VPN = Off; restore DHCP/Automatic after testing | Yes: macOS root/TUN/pf + separately installed GPL-3.0 sing-box (not bundled) |
| Advanced/developer WireGuard VPN opt-in | **RC opt-in / macOS only; NOT Wi-Fi-only** | Phone must run a WireGuard client, import peer config/QR, and enable VPN tunnel | No root/TUN/pf/sing-box |
| Passive sniff | Experimental / macOS only | none (same interface) | Yes (BPF) |
| Legacy pf `rdr` gateway | **Legacy / unsupported** | do not use | — |

Ordinary Wi-Fi-only gateway mode is **only** the transparent SingBox/TUN/pf path
(ADR-0021). WireGuard is a VPN protocol: it requires a WireGuard client and
tunnel on the phone, cannot be enabled by setting only phone Wi-Fi gateway or
HTTP proxy fields, and is kept as an explicit advanced/developer opt-in outside
ordinary onboarding.

The explicit proxy is the only Core capture mode. It covers apps that honour the
system proxy; apps with certificate pinning can still reject MITM.

## HTTP proxy (supported)

```bash
proxybot start
# Web UI: http://127.0.0.1:8899
```

- Set the phone Wi-Fi HTTP proxy to `<computer LAN IP>:8088` (leave Router/Gateway
  and DNS unchanged, and keep IP settings on DHCP/Automatic).
- In the Web UI **Setup** tab, show the public CA QR code. On the phone scan it
  with the camera → open the public CA page (`http://<computer LAN IP>:8090/`) →
  tap **Download CA certificate** → manually install and trust it:
  - iOS: Settings → General → VPN & Device Management → install the profile, then
    Settings → General → About → Certificate Trust Settings → enable full trust
    for “ProxyBot Local CA”.
  - Android (tested Xiaomi/MIUI Android 13 path): Settings → Security → More
    security settings → Encryption & credentials → Install a certificate → CA
    certificate; confirm “ProxyBot Local CA” under Trusted credentials → User
    (other OEM menus may differ). Android 7+ user CAs only affect clients that
    honor them; MIUI/OEM browsers, system tools and certificate-pinned apps may
    warn or fail. Do not disable security warnings or root the phone.
  - Only transfer the public `ca.crt`; never share `ca.key`, private keys or peer
    configs/QRs.
- No pf, NAT, IP forwarding or admin rights.
- A stopped ProxyBot only affects proxied apps; the device can still browse.
- **MIUI stale-proxy cache:** if Xiaomi/MIUI still sends network validation or
  traffic to an old proxy after the Wi-Fi proxy is restored to Off/None
  (toggling Wi-Fi may not clear it), reboot the phone to clear the cached proxy,
  then confirm normal browsing.
- The default data directory is the shared Lite/Desktop product profile
  (`~/Library/Application Support/ProxyBot` on macOS,
  `%LOCALAPPDATA%\ProxyBot` on Windows): one CA, history, canonical
  `rules/apps.yaml`, passthrough and Gateway/WireGuard state. Desktop uses the
  same directory. Switch clients sequentially; `proxybot start` reports the
  profile path and public CA `CA SHA-256` fingerprint. `--data-dir` /
  `PROXYBOT_DATA_DIR` remain explicit isolated test/development profiles.
- The profile is single-writer: `profile.lock` is held via an OS advisory lock
  and `profile.json` (discovery v2: client, PID/start identity, profile hash,
  public CA SHA-256 fingerprint, capabilities, schema generation, listener
  ports, loopback UI URL for Lite; never keys/tokens) is atomically published
  after CA/listeners are ready and removed on clean shutdown. A concurrent
  `proxybot start` or Desktop start fails non-zero before DB/CA/listener side
  effects, reports the owning client (`ProxyBot Lite`/`ProxyBot Desktop`) and
  Lite UI URL when available, and suggests an isolated profile directory. No
  read-only attach or automatic takeover. Crash/SIGKILL recovery is automatic
  because the kernel releases the lock and stale discovery is safely replaced.
  Schema generation (`proxybot_schema_meta`,
  `generation`/`min_reader`/`max_writer`) is negotiated before any database
  write; newer incompatible or malformed schemas are rejected and failed
  migrations roll back. Published older binaries cannot retroactively enforce
  the negotiation. Old isolated profiles (including retired directories) are
  never auto-imported/merged or trusted, and `ca.key` is never copied; legacy
  Desktop `rules/rules.yaml` is renamed to `apps.yaml` only when `apps.yaml` is
  absent. `proxybot uninstall` keeps data by default; `--purge` is explicit and
  refuses while a Lite/Desktop owner holds the profile. See
  [`docs/profile-sharing.md`](../docs/profile-sharing.md) and
  [`docs/profile-lease-protocol.md`](../docs/profile-lease-protocol.md).

## Wi-Fi-only Gateway Beta (macOS, transparent SingBox/TUN/pf)

See [ADR-0021](../docs/adr/0021-wifi-only-gateway-and-ca-onboarding.md) and
[Gateway Beta](docs/gateway-beta.md) for the decision record. Gateway remains
**Beta**; the ordinary Wi-Fi-only gateway is the existing transparent
SingBox/TUN/pf path and is macOS-only. The Rust WireGuard data plane remains
available only as an explicit **advanced/developer VPN opt-in** and is **not**
a Wi-Fi-only gateway path (it requires a WireGuard client, peer config/QR and
VPN tunnel on the phone). No GA, default switch, stable Gateway Release or
physical-device acceptance is claimed.

Phone-side steps (Wi-Fi only): on the tested Xiaomi/MIUI Android 13 phone,
open Wi-Fi details → **IP settings → Static**, enter an unused same-subnet
phone IP, set **Router/Gateway** to the Mac's reachable LAN IPv4, set **DNS** to
the value previously issued by the router/DHCP, and set **HTTP proxy = Off**
and **VPN = Off** (other Android menus may differ). Phone-side setup needs no
root/ADB and no router change. After testing, restore IP settings to
**DHCP/Automatic**, leave Wi-Fi on automatic when Gateway is not running, and
confirm networking recovers. The explicit HTTP proxy needs only a manual HTTP
proxy and keeps DHCP/Automatic.

Prerequisites are explicit:

- **macOS root/admin** privileges for TUN/pf and sing-box supervision (operator
  runs `sudo proxybot gateway start ...` or installs a LaunchDaemon; ProxyBot
  does not self-elevate).
- A separately installed, unmodified **GPL-3.0 `sing-box`** built with
  `-tags with_gvisor` (v1.14.4-compatible baseline). ProxyBot does **not**
  bundle, link or redistribute sing-box; operator GPL compliance and
  installation are the operator's responsibility.
- ProxyBot running as the normal user (default local capture proxy
  `127.0.0.1:8088`).
- Run `proxybot gateway doctor` first; it is read-only and never executes a
  user-supplied path or prints secrets. `BLOCKED`, `WARN` and `UNKNOWN` checks
  are not "ready". If root/TUN/pf or external sing-box is unavailable, or the
  phone/OS cannot set a Wi-Fi gateway address, fall back to explicit HTTP proxy
  with an honest explanation.

```bash
# terminal 1 (normal user; same --data-dir/ports)
proxybot start --no-open

# terminal 2: read-only availability check, then ordinary Wi-Fi-only Gateway
proxybot gateway doctor
sudo proxybot gateway start --transport singbox --singbox /path/to/sing-box
proxybot gateway status
sudo proxybot gateway stop           # restore pf/forwarding/Wi-Fi automatic
```

Optional policies (SingBox path):

```bash
sudo proxybot gateway start --block-quic       # UDP/443 reject for fallback test
sudo proxybot gateway start --devices minimal/examples/devices.json
proxybot singbox-config --block-quic           # generate config only
```

The local Web UI **Setup** and **Gateway** tabs show the same read-only
availability checks (privileges, external sing-box, lease, local capture proxy,
TUN/pf warnings/unknown) and never report unknown/blocked checks as ready.

What the transparent Gateway does:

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

## Advanced/developer WireGuard VPN opt-in (not Wi-Fi-only)

WireGuard is a VPN protocol, not an ordinary Wi-Fi-only gateway. The phone must
run a WireGuard client, import a one-time peer config/QR, and enable a VPN
tunnel; changing only phone Wi-Fi gateway/HTTP-proxy fields cannot establish
WireGuard. It is out of ordinary onboarding. When explicitly selected it does
not require root/TUN/pf/launchd/sing-box.

```bash
proxybot gateway peer add "Phone" --qr terminal
proxybot gateway start --transport wireguard
proxybot gateway status
proxybot gateway stop
proxybot gateway doctor --transport wireguard
```

Device DNS defaults to `10.7.0.1` (relayed to the configured upstream);
AllowedIPs are IPv4-first `0.0.0.0/0`. Effective policy: IPv4 TCP/80 and
TCP/443 captured; UDP/53 to the WireGuard server relayed to the configured
upstream; other UDP including QUIC/UDP/443 and IPv6 fail-closed blocked and
counted; no direct UDP NAT or QUIC/DNS decryption/inspection is claimed.
`--block-quic` is unsupported for WireGuard and rejected rather than reported
as direct. One-time device private keys/config/QR are printed to stdout only
and never persisted by ProxyBot or shown in the Web UI. The default `gateway
start` remains SingBox; WireGuard is selected only with `--transport
wireguard`.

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
PROXYBOT_VERSION=2.3.1 sh minimal/install.sh   # latest published release
PROXYBOT_LOCAL_BINARY=<release-binary> sh minimal/install.sh
PROXYBOT_PREFIX=/usr/local/bin sh minimal/install.sh
```

The script downloads the matching macOS archive, verifies SHA-256, and installs
`proxybot` (default `~/.local/bin`). No Rust/Node/Python toolchain required.
Published **2.3.1** (`minimal-v2.3.1`) assets are unsigned/unnotarized
community artifacts that include M1 coverage foundations, shared profile inputs
and the Rust WireGuard Gateway RC opt-in. Historical 2.2.0 and 2.1.1 assets remain
unchanged. Gatekeeper may warn or block depending on download path/policy; do
not disable Gatekeeper.

For the current Gateway RC from source 2.3.1 (unsigned community build):

```bash
sh minimal/package.sh
ls minimal/dist/proxybot-min-*-apple-darwin.tar.gz.sha256
(cd minimal/dist && shasum -a 256 -c proxybot-min-*-apple-darwin.tar.gz.sha256)
PROXYBOT_LOCAL_ARCHIVE="$PWD/minimal/dist/$(ls minimal/dist | grep 'proxybot-min-.*\.tar\.gz$' | head -1)" \
  PROXYBOT_PREFIX="$HOME/.local/bin" sh minimal/install.sh
proxybot --version                     # source build: proxybot 2.3.1
```

The local archive contains `proxybot`, `LICENSE`, `THIRD_PARTY.md`, inventory,
SBOM, license texts and `uninstall.sh`; no sing-box/GPL binary. It is an
unsigned community artifact: no Developer ID/notarization/Gatekeeper claim; the
arm64 linker may attach an ad-hoc signature (not Apple signing).

### Windows x64

The published **2.3.1** CLI release (`minimal-v2.3.1`) includes
`proxybot-min-x86_64-pc-windows-msvc.zip` and its `.sha256` file (unsigned
community, no Authenticode claim). Historical 2.1.1 hosted CI on `windows-latest`
passed tests, archive/checksum checks, web UI/CA startup and explicit HTTP proxy
capture; the physical Windows x64 lane (MIN-9) is canceled because hardware is
unavailable — not passed and not pending, and 2.3.1 has not been physically
tested on Windows. In PowerShell,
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
proxybot gateway start --transport singbox  # Wi-Fi-only Gateway Beta (root + external sing-box required)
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
- **Setup** — public CA QR (scan → public CA page → download `ca.crt` → manual install/trust), Wi-Fi-only HTTP proxy and transparent SingBox Gateway guidance with read-only availability checks, and a separate advanced/developer WireGuard VPN opt-in (not Wi-Fi-only).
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
Store (ADR-0020, 2026-12-27). Published 2.0.0/2.1.1/2.2.0 and 2.3.1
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
- [`docs/profile-sharing.md`](../docs/profile-sharing.md) — shared Lite/Desktop profile/CA, migration, uninstall retention and isolation policy.
- [`docs/release-checklist.md`](../docs/release-checklist.md) — release gates.
- [`docs/adr/`](../docs/adr/README.md) — binding decisions.
