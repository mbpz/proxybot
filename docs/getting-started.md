# Getting started

This guide covers the supported explicit HTTP proxy path (default) and the
optional macOS Gateway Beta paths. The default explicit proxy needs no admin
rights and does not change the computer's routing.

## Requirements

- macOS (Apple Silicon or Intel) or Windows x64.
- A test iPhone/Android device on the same Wi-Fi network.
- No Rust, Node or Python toolchain needed for installation.

## Platform status

| Platform | Latest published release | Release verification | Physical-device acceptance |
| --- | --- | --- | --- |
| macOS arm64/x64 | **2.3.0** archives in `minimal-v2.3.0` | `minimal-v2.3.0` published 2027-01-01T06:58:33Z (GitHub Release `ProxyBot CLI v2.3.0`; macOS arm64/x64, Windows x64 ZIP, checksums, install/uninstall, manifest and unsigned reports present). Historical 2.1.1 CI run `51889312128` / release run `51890630390` remains recorded below. | Historical 2.1.1 evidence: hosted clean ARM64 VM install/System-keychain trust **PASS=87/0** (not a physical Mac); local isolated 0.1.13→2.1.1 upgrade 100/100 + fresh 32/32; real Mi 10 explicit-proxy with user CA/Chrome and MIUI limitation. 2.3.0 physical-device matrix was not re-run; physical-Mac interactive Gateway remains open; unsigned community artifacts (no Apple signing/Gatekeeper claim); Intel physical lane Canceled (MIN-10, not passed). |
| Windows x64 | **2.3.0** ZIP in `minimal-v2.3.0` | `minimal-v2.3.0` includes `proxybot-min-x86_64-pc-windows-msvc.zip` and `.sha256` (unsigned community, no Authenticode claim). Historical 2.1.1 CI run `51889312128` passed tests, package, web UI/CA/HTTP smoke. | Canceled — hardware unavailable (MIN-9, not passed); no physical Windows device proxy/CA/firewall checks, and 2.3.0 was not physically tested on Windows. |

**2.3.0 is the latest published release** as `minimal-v2.3.0` (GitHub Release
`ProxyBot CLI v2.3.0`, published 2027-01-01T06:58:33Z; annotated tag
`minimal-v2.3.0` -> `b2e2b32`) for macOS arm64/x64 and Windows x64. It is an
unsigned open-source community build that includes M1 per-class L3/L4 flow
evidence, shared Lite/Desktop profile inputs and the Rust WireGuard Gateway
Release Candidate opt-in; Gateway remains Beta with SingBox Beta
default/fallback; the physical iPhone/Android/desktop WireGuard matrix is
incomplete; no Apple Developer ID/notarization/Gatekeeper claim is made.
Historical **2.1.1** (`minimal-v2.1.1` -> `5eba36e`) predates the Rust WireGuard
Gateway code and remains immutable; its release notes are
`docs/status/2026-12-26-release-2.1.1.md`. Hosted CI and physical acceptance of
2.1.1 are historical evidence, not a claim that the 2.3.0 physical matrix was
re-run.

The published **2.3.0** artifacts above are the Lite CLI. The Desktop
`desktop-v0.0.2-preview.2` is a separate **unsigned Preview** GitHub prerelease
(ad-hoc integrity signature only; not Developer ID signed, not notarized, not
stable/GA and not Apple-trusted) that bundles the same-commit Lite 2.3.0
Gateway sidecar.

Hosted CI runs on hosted runners; it does not replace physical-device acceptance.

## Install on macOS

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version                     # expected: proxybot 2.3.0
```

The installer verifies the release archive checksum and installs to
`~/.local/bin` by default. Add it to `PATH` if needed:

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
source ~/.zshrc
```

Pin `PROXYBOT_VERSION=2.3.0` if a reproducible version is preferred:

```bash
PROXYBOT_VERSION=2.3.0 sh minimal/install.sh
```

From a checkout (source version 2.3.0 includes the Rust WireGuard Gateway RC):

```bash
sh minimal/package.sh
(cd minimal/dist && shasum -a 256 -c proxybot-min-*-apple-darwin.tar.gz.sha256)
PROXYBOT_LOCAL_ARCHIVE="$PWD/minimal/dist/$(ls minimal/dist | grep 'proxybot-min-.*\.tar\.gz$' | head -1)" \
  PROXYBOT_PREFIX="$HOME/.local/bin" sh minimal/install.sh
proxybot --version
# or development build/install:
sh minimal/dev-install.sh
```

macOS community artifacts are **unsigned / not Developer ID signed / not
notarized** (ADR-0020); no Apple signing/Gatekeeper claim is made. On arm64 the
Rust linker may attach an ad-hoc linker signature (not Apple signing);
Gatekeeper may warn or block depending on download path/policy. See
[Gateway community release notes](gateway-release-notes.md).

## Install on Windows x64

The published **2.3.0** CLI release (`minimal-v2.3.0`) includes
`proxybot-min-x86_64-pc-windows-msvc.zip` and its `.sha256` file (unsigned
community, no Authenticode claim). The physical Windows x64 lane (MIN-9) was
canceled because hardware is unavailable — not passed and not pending; 2.3.0
was not physically tested on Windows. In PowerShell:

```powershell
$zip = 'proxybot-min-x86_64-pc-windows-msvc.zip'
$expected = (Get-Content "$zip.sha256").Split(' ')[0]
if ((Get-FileHash -Algorithm SHA256 $zip).Hash -ne $expected) { throw 'Checksum mismatch' }
Expand-Archive $zip -DestinationPath "$env:LOCALAPPDATA\Programs\ProxyBot" -Force
& "$env:LOCALAPPDATA\Programs\ProxyBot\proxybot.exe" start
```

Allow access on private networks when Windows Firewall asks. The Windows build
implements the explicit HTTP proxy mode only. Hosted CI is not physical-device
acceptance: the device proxy, CA page trust, HTTPS capture, firewall prompt and
uninstall path were not verified on a real Windows machine. Data is stored in
`%LOCALAPPDATA%\ProxyBot`, the same shared product profile used by Desktop.

## Shared Lite / Desktop profile and CA

Lite and Desktop use the same default product profile: on macOS
`~/Library/Application Support/ProxyBot`, on Windows `%LOCALAPPDATA%\ProxyBot`.
The profile holds one CA (`ca.pem`/`ca.key`), history SQLite, canonical shared
rules `rules/apps.yaml`, passthrough and Gateway/WireGuard state. Install the
phone CA once; stopping one client and starting the other reuses the same CA,
history and rules without reinstalling the phone certificate. Both clients
report the active profile path and public CA SHA-256 fingerprint (Lite prints
`CA SHA-256` on `start`; Desktop Setup shows `profile path=... · CA SHA-256=...`).

Only one client may own the profile at a time. A concurrent Lite/Desktop start
fails with a busy message naming the owning client (and Lite's UI URL when
applicable) and leaves the profile untouched; stop the owner before starting
the other client. There is no simultaneous read-only attach or automatic
takeover. Use Lite `--data-dir`/`PROXYBOT_DATA_DIR` or Desktop
`PB2_DATA_DIR`/`PROXYBOT_DATA_DIR` only for explicitly isolated test/development
profiles. Old isolated profiles and retired directories are not imported/merged
or trusted automatically; `ca.key` is never copied. `proxybot uninstall` keeps
profile data by default; `--purge` is explicit and refuses while the profile is
owned by Lite or Desktop. Desktop uninstall removes only `ProxyBot.app`.
See [profile-sharing.md](profile-sharing.md).

## Start capture

```bash
proxybot start
```

The CLI prints:

```text
Web UI          http://127.0.0.1:8899
Explicit proxy  <computer LAN IP>:8088
CA page         http://<computer LAN IP>:8090/
```

The web UI is loopback-only; the CA page and proxy are reachable on the LAN.

## Connect the device (Wi-Fi only)

Ordinary onboarding changes only the phone's Wi-Fi settings and never requires a
WireGuard client or VPN app. The certificate flow is unified: **public CA QR in
Setup → phone scans QR and opens the public CA page → downloads `ca.crt` →
manually installs/trusts it**. The QR encodes only `http://<computer LAN IP>:8090/`
and never contains `ca.key`, peer configs or secrets.

1. Connect the phone to the same Wi-Fi as the computer.
2. In the local Web UI **Setup** tab, show the **public CA QR code** and scan it
   with the phone camera. The phone opens the public CA page served by the
   computer (`http://<computer LAN IP>:8090/`).
3. Tap **Download CA certificate**, then install and trust it manually:
   - iOS: Settings → General → VPN & Device Management → install the profile,
     then Settings → General → About → Certificate Trust Settings → enable full
     trust for “ProxyBot Local CA”.
   - Android (tested path on Xiaomi/MIUI Android 13): Settings → Security →
     **More security settings** → Encryption & credentials → Install a
     certificate → CA certificate; confirm “ProxyBot Local CA” under Trusted
     credentials → User. Other OEM menus may differ. Android 7+ user CAs only
     affect clients that honor them; MIUI/OEM browsers, system tools and
     certificate-pinned apps may warn or fail. Do not disable security warnings
     or root the phone.
   - Only transfer public `ca.crt`; never share `ca.key`, private keys or peer
     configs/QRs. No host OS trust is needed for the device proxy.
4. Choose one Wi-Fi-only capture option:
   - **Explicit HTTP proxy (default, no admin):** on the phone set Wi-Fi →
     Configure proxy → Manual → Server `<computer LAN IP>:8088`. Leave
     Router/Gateway and DNS unchanged and keep IP settings on DHCP/Automatic.
   - **Optional Wi-Fi-only Gateway (macOS Beta, transparent SingBox/TUN/pf):**
     on the tested Xiaomi/MIUI Android 13 phone, open Wi-Fi details → **IP
     settings → Static**, enter an unused same-subnet phone IP, set
     **Router/Gateway** to `<computer LAN IP>`, **DNS** to the value previously
     issued by the router/DHCP, and **HTTP proxy = Off** and **VPN = Off** (other
     Android menus may differ); phone-side setup needs no root/ADB and no router
     change. After testing, switch IP settings back to **DHCP/Automatic** and
     confirm networking recovers. This is the only ordinary
     Wi-Fi-only gateway path and does not use WireGuard. It requires macOS
     root/TUN/pf plus a separately installed, unmodified GPL-3.0 sing-box built
     with `-tags with_gvisor` (ProxyBot does not bundle it and does not
     self-elevate). Check `proxybot gateway doctor` in the local Web UI before
     starting; blocked/warning/unknown checks are not ready. If the phone cannot
     set a Wi-Fi gateway or the Mac prerequisites are unavailable, use explicit
     HTTP proxy instead.

## Verify HTTPS

Open `https://example.com` and check the Live tab. A real request row with URL,
method and status means the MITM path works. A TLS/SNI-only row is not enough.

If the CA page is unreachable from the device:

- confirm the device and computer are on the same LAN;
- check the host firewall;
- avoid guest/AP-isolated Wi-Fi;
- verify the CA page from the computer first:
  ```bash
  curl -I "http://<computer LAN IP>:8090/"
  ```

## Stop and restore

1. On the phone, restore Wi-Fi HTTP proxy to Off/Automatic. If you used the
   Wi-Fi-only Gateway, restore IP settings to DHCP/Automatic and the Wi-Fi
   Router/Gateway to Automatic, and keep HTTP proxy Off.
2. **MIUI stale-proxy cache:** if Xiaomi/MIUI still sends network validation or
   traffic to an old proxy after the Wi-Fi proxy is set to Off/None (toggling
   Wi-Fi may not clear it), reboot the phone to clear the cached proxy, then
   confirm normal browsing.
3. Stop Gateway if it is running (`sudo proxybot gateway stop` on the Mac) and
   stop ProxyBot with Ctrl+C.
4. Confirm normal browsing still works.
5. Remove “ProxyBot Local CA” from the phone trust store (iOS profile/trust
   settings; Android Trusted credentials → User) when it is no longer needed.

## Gateway Beta

Gateway is macOS only and a separate **Beta** path. Per
[ADR-0021](adr/0021-wifi-only-gateway-and-ca-onboarding.md), the ordinary
Wi-Fi-only gateway is **only** the transparent SingBox/TUN/pf path: on the
tested Xiaomi/MIUI Android 13 phone open Wi-Fi details → IP settings → Static
with an unused same-subnet phone IP, Router/Gateway = the Mac's reachable LAN
IPv4, DNS = the router/DHCP value, HTTP proxy = Off and VPN = Off (other Android
menus may differ); after testing restore DHCP/Automatic and confirm networking
recovers. The explicit HTTP proxy needs only a manual HTTP proxy and keeps
DHCP/Automatic. It requires macOS root/TUN/pf and a separately
installed, unmodified GPL-3.0 sing-box built with `-tags with_gvisor`; ProxyBot
does not bundle or redistribute it, and does not self-elevate. Run
`proxybot gateway doctor` first and treat blocked/warning/unknown checks as not
ready; fall back to explicit HTTP proxy when unavailable.

WireGuard is a VPN protocol and is **not** a Wi-Fi-only gateway: the phone must
run a WireGuard client, import a peer config/QR and enable a VPN tunnel. It is
kept only as an explicit advanced/developer opt-in outside ordinary onboarding;
it does not require root/TUN/pf/sing-box. The default `gateway start` remains
the transparent SingBox path (Beta), and WireGuard is selected only with
`--transport wireguard`. No GA, default switch, or physical-device acceptance
is claimed. Published `minimal-v2.3.0` includes the Gateway code; historical
2.1.1 predates it. See [Gateway Beta](gateway-beta.md) and
[Gateway release notes](gateway-release-notes.md).

## Uninstall / update

The commands below are macOS only. On Windows, stop ProxyBot, then remove its
extracted folder; remove `%LOCALAPPDATA%\ProxyBot` only if you want to delete
the shared history, rules and local CA (Desktop uses the same profile). Remove
the device CA separately.

```bash
proxybot update
proxybot uninstall              # prompts for data and verified CA removal
proxybot uninstall --purge --yes
```

The system-trusted CA is not removed by uninstalling the binary; remove it in
Keychain/iOS Settings separately. `proxybot uninstall` keeps the shared profile
by default; `--purge`/`--yes` is the explicit product-data deletion choice and
refuses if Lite or Desktop still owns the profile. Desktop Preview uninstall
removes only `ProxyBot.app` and never the shared profile.
