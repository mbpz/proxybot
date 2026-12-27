# Getting started

This guide uses the supported explicit HTTP proxy path. It needs no admin rights
and does not change the computer's routing.

## Requirements

- macOS (Apple Silicon or Intel) or Windows x64.
- A test iPhone/Android device on the same Wi-Fi network.
- No Rust, Node or Python toolchain needed for installation.

## Platform status

| Platform | Published release | Hosted CI | Physical-device acceptance |
| --- | --- | --- | --- |
| macOS arm64/x64 | 2.1.1 archives in `minimal-v2.1.1` | Passed (`51889312128`; release run `51890630390`) | Hosted clean ARM64 VM published-install/System-keychain trust **PASS=87/0** (not physical Mac); local isolated 0.1.13→2.1.1 upgrade 100/100 + fresh 32/32; real Mi 10 explicit-proxy with MIUI limitation; physical-Mac interactive Gateway open; unsigned community artifacts (no Apple signing/Gatekeeper claim); Intel physical lane Canceled (MIN-10, not passed) |
| Windows x64 | 2.1.1 ZIP in `minimal-v2.1.1` | Passed (`51889312128`): tests, package, web UI/CA/HTTP smoke | Canceled — hardware unavailable (MIN-9, not passed); no physical device proxy/CA/firewall checks |

**2.1.1 is the latest published release** as `minimal-v2.1.1` (GitHub Release
`ProxyBot CLI v2.1.1`, published 2026-12-26T03:49:54Z) for macOS arm64/x64 and
Windows x64. **Source version 2.2.0 is prepared for the upcoming
`minimal-v2.2.0` unsigned community release** (includes Rust WireGuard Gateway
RC opt-in; Gateway remains Beta with SingBox Beta default/fallback; physical
iPhone/Android/desktop WireGuard matrix incomplete; no Apple Developer ID/
notarization/Gatekeeper claim). Tag/CI publication is a supervisor action and
has not occurred yet.
Hosted CI run `51889312128`, Pages run `51889312113` and tag release run
`51890630390` succeeded (the arm64 job was cancelled once while queued for 15
minutes due to macOS capacity; the same job rerun succeeded); all 10 assets
matched `.sha256` files and GitHub API digests. It supersedes the unpublished
2.0.1 candidate and the preserved `minimal-v2.1.0` tag, which has no GitHub
Release (release run `51887485377` was cancelled twice on arm64 `macos-14`
before runner allocation, publish skipped). Evidence for 2.1.1: isolated local
0.1.13→2.1.1 upgrade PASS=100/100 plus fresh 2.1.1+purge PASS=32/32 (temp
HOME/CA, non-root; not external clean Mac/system keychain); real Mi 10 same-LAN
explicit-proxy HTTP/HTTPS with Android user CA/Chrome (MIUI HTTPS limitation;
not Gateway phone path); GitHub-hosted ephemeral macOS 26.7.3 ARM64 VM root
Gateway subset PASS=54/0 (not physical Mac; interactive sleep/wake/Wi-Fi/CIDR/
phone Gateway uncovered). Windows physical (MIN-9) and Intel physical (MIN-10)
lanes were canceled due unavailable hardware — not passed and not pending.
Hosted clean ARM64 VM run `51904935024` additionally passed published install,
System-keychain CA trust, captured HTTPS and product uninstall cleanup
(**PASS=87/0**, not a physical Mac). Interactive physical-Mac Gateway remains
uncovered; Apple Developer ID signing/notarization/Gatekeeper is no longer a
release blocker or claim (unsigned open-source community policy, ADR-0020). See
`docs/status/2026-12-26-min11-clean-host-validation.md` and
`docs/status/2026-12-26-release-2.1.1.md`.

Hosted CI runs on hosted runners; it does not replace physical-device acceptance.

## Install on macOS

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version
```

The installer verifies the release archive checksum and installs to
`~/.local/bin` by default. Add it to `PATH` if needed:

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
source ~/.zshrc
```

From a checkout (source version 2.2.0 includes the Rust WireGuard Gateway RC;
the published 2.1.1 tag predates it):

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

The published 2.1.1 CLI release includes
`proxybot-min-x86_64-pc-windows-msvc.zip` and its `.sha256` file; the upcoming
`minimal-v2.2.0` release will publish the version 2.2.0 Windows x64 ZIP
(unsigned community, no Authenticode claim). Hosted CI
passed tests, archive/checksum checks, web UI/CA startup and explicit HTTP proxy
capture; the physical Windows x64 lane (MIN-9) was canceled because hardware is
unavailable — not passed and not pending. In PowerShell:

```powershell
$zip = 'proxybot-min-x86_64-pc-windows-msvc.zip'
$expected = (Get-Content "$zip.sha256").Split(' ')[0]
if ((Get-FileHash -Algorithm SHA256 $zip).Hash -ne $expected) { throw 'Checksum mismatch' }
Expand-Archive $zip -DestinationPath "$env:LOCALAPPDATA\Programs\ProxyBot" -Force
& "$env:LOCALAPPDATA\Programs\ProxyBot\proxybot.exe" start
```

Allow access on private networks when Windows Firewall asks. The Windows build
implements the explicit HTTP proxy mode only. Hosted CI is not physical-device
acceptance: the Windows physical lane was canceled due unavailable hardware, not
passed. Do not treat Windows as device-accepted; the device proxy, CA page
trust, HTTPS capture, firewall prompt and uninstall path were not verified on a
real Windows machine. Data is stored in `%LOCALAPPDATA%\ProxyBot`.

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
   - Android: Settings → Security → Encryption & credentials → Install a
     certificate → CA certificate; confirm “ProxyBot Local CA” under Trusted
     credentials → User. Android 7+ user CAs only affect clients that honor
     them; MIUI/OEM browsers, system tools and certificate-pinned apps may warn
     or fail. Do not disable security warnings or root the phone.
   - Only transfer public `ca.crt`; never share `ca.key`, private keys or peer
     configs/QRs. No host OS trust is needed for the device proxy.
4. Choose one Wi-Fi-only capture option:
   - **Explicit HTTP proxy (default, no admin):** on the phone set Wi-Fi →
     Configure proxy → Manual → Server `<computer LAN IP>:8088`. Leave
     Router/Gateway and DNS unchanged.
   - **Optional Wi-Fi-only Gateway (macOS Beta, transparent SingBox/TUN/pf):**
     on the phone set Wi-Fi **Router/Gateway** to `<computer LAN IP>` and
     **HTTP proxy = Off**; DNS can stay on the router. This is the only ordinary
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
   Wi-Fi-only Gateway, restore Wi-Fi Router/Gateway to Automatic/DHCP and keep
   HTTP proxy Off.
2. Stop Gateway if it is running (`sudo proxybot gateway stop` on the Mac) and
   stop ProxyBot with Ctrl+C.
3. Confirm normal browsing still works.
4. Remove “ProxyBot Local CA” from the phone trust store (iOS profile/trust
   settings; Android Trusted credentials → User) when it is no longer needed.

## Gateway Beta

Gateway is macOS only and a separate **Beta** path. Per
[ADR-0021](adr/0021-wifi-only-gateway-and-ca-onboarding.md), the ordinary
Wi-Fi-only gateway is **only** the transparent SingBox/TUN/pf path: on the
phone set Wi-Fi Router/Gateway = the Mac's reachable LAN IP and HTTP proxy =
Off (DNS may stay on the router). It requires macOS root/TUN/pf and a separately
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
is claimed. Source version 2.2.0 (prepared for upcoming `minimal-v2.2.0`)
includes the Gateway code; published 2.1.1 predates it. See
[Gateway Beta](gateway-beta.md) and [Gateway release notes](gateway-release-notes.md).

## Uninstall / update

The commands below are macOS only. On Windows, stop ProxyBot, then remove its
extracted folder; remove `%LOCALAPPDATA%\ProxyBot` only if you want to delete
the history, rules and local CA. Remove the device CA separately.

```bash
proxybot update
proxybot uninstall              # prompts for data and verified CA removal
proxybot uninstall --purge --yes
```

The system-trusted CA is not removed by uninstalling the binary; remove it in
Keychain/iOS Settings separately.
