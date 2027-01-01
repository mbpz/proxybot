# Getting started

ProxyBot is installed on **one host computer**. The device being tested installs
no ProxyBot app: it only downloads the public CA and uses its normal network
settings. For every OS and both modes, use the [User Manual](manual.md).

## 1. Choose Lite or Desktop

They are independent editions. Pick one; either one provides the complete
ordinary workflow.

| Edition | Current published download | Notes |
| --- | --- | --- |
| **Lite** | [`minimal-v2.3.0`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.0) | Small CLI + browser UI; macOS arm64/x64 and Windows x64 |
| **Desktop** | [`desktop-v0.0.2-preview.2`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.2) | Native macOS arm64 unsigned Preview; engine and Gateway sidecar are included |

Do not install Lite separately to complete Desktop. Lite does not require
Desktop. Current Desktop is an unsigned community Preview, not a signed stable
release. No Linux host package is published in these releases.

## 2. Start the host

Keep the host and client device on the same Wi-Fi/LAN.

- Lite HTTP proxy: run `proxybot start`.
- Desktop HTTP proxy: open **Traffic** and start the local proxy if needed.
- Gateway: start the WiFi-only Gateway from Desktop **Gateway** or Lite
  `gateway start`. The ordinary Gateway currently requires a macOS host,
  administrator permission/TUN/pf, and an operator-installed external GPL-3.0
  `sing-box` built with `with_gvisor`. ProxyBot does not bundle it.

Read the **Host IP** and HTTP proxy port (`8088` normally) shown by the app.

## 3. Configure the client

Both modes share the same first step:

1. Open `http://<Host IP>:8090/` and download `proxybot-ca.crt`.
2. Trust it in the client's operating-system credential settings. Android and
   iOS use the standard CA/profile flow; Windows/macOS/Linux may use the OS
   certificate manager or browser trust store.

Then choose one mode:

| Mode | What changes on the client | Core settings |
| --- | --- | --- |
| **HTTP proxy** | Proxy only | Host `<Host IP>`, port `8088`; keep DHCP and DNS automatic |
| **Wi-Fi-only Gateway** | IPv4 gateway | Static unused same-subnet client IP, Router/Gateway `<Host IP>`, DNS `<router DNS>`, proxy/VPN Off; restore DHCP after testing |

The [User Manual](manual.md) lists the exact Android, iOS, Windows, macOS and
Linux screens separately for both modes. Linux distributions do not share one
universal Wi-Fi/CA UI; the manual gives GNOME/KDE steps and certificate notes.

## 4. Verify and restore

Open `https://example.com`. With the CA trusted and no certificate pinning, the
request appears in Lite Web UI or Desktop Traffic. UDP, QUIC and DNS are not
decrypted.

After testing, turn the proxy off or restore DHCP/Automatic, stop the Gateway or
proxy, and remove the ProxyBot CA and downloaded certificate unless you are still
testing.

## Release status and support boundaries

The current published Lite release is **2.3.0**, an unsigned open-source
community build. Current Desktop is the unsigned **0.0.2 Preview 2**
prerelease and bundles the Lite 2.3.0 Gateway sidecar. See the
[current release page](release-2.3.0-preview2.md), [status](status.md) and
[release checklist](release-checklist.md) for exact evidence and platform
boundaries. Hosted CI is not physical-device acceptance.
