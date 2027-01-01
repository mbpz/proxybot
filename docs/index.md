![ProxyBot logo](assets/brand/ProxyBot.svg)

# ProxyBot

**Inspect HTTP/HTTPS traffic from phones and computers through one host.**

ProxyBot runs on one host computer and offers two independent editions. The
tested device installs no ProxyBot app: it downloads the public CA and uses the
operating system's own network settings.

## Choose one edition

| Edition | Current release | Use it for |
| --- | --- | --- |
| **Lite** | [`minimal-v2.3.1`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1) | Small CLI + browser UI; macOS arm64/x64 and Windows x64 |
| **Desktop** | [`desktop-v0.0.2-preview.3`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.2-preview.3) | Native macOS arm64 unsigned Preview; engine and Gateway sidecar included |

Either edition provides the complete ordinary workflow on macOS. Desktop does
not require a separately installed Lite, and Lite does not require Desktop.

[User manual](manual.md){ .md-button .md-button--primary }
[Quick start](getting-started.md){ .md-button }
[Current release](release-2.3.1-preview3.md){ .md-button }

## Use in four steps

1. **Start one host edition** on the same Wi-Fi/LAN as the client device.
2. **Download and trust the public CA** from `http://<Host IP>:8090/`.
3. **Choose one client mode:**

   | Mode | Client network settings |
   | --- | --- |
   | **HTTP proxy** | Proxy `<Host IP>:8088`; keep DHCP, gateway and DNS automatic |
   | **Wi-Fi-only Gateway** | Unused same-subnet static IP, Router/Gateway `<Host IP>`, router DNS, proxy/VPN Off; restore DHCP after testing |

4. **Open `https://example.com` to verify**, then restore the client and stop
   the host service.

The [User Manual](manual.md) gives separate Android, iOS, Windows, macOS and
Linux steps for both modes. Linux is supported here as a client; published
Desktop/Lite host packages in 2.3.1 target macOS, plus Windows x64 for Lite.

## Capabilities and limits

- HTTP/HTTPS/WebSocket headers, bodies, history, rules and exports when the
  client trusts the CA and does not pin certificates.
- Ordinary Wi-Fi-only Gateway forwards through the macOS SingBox/TUN/pf path.
  It requires administrator/TUN/pf support and an operator-installed external
  GPL-3.0 `sing-box`, which ProxyBot does not bundle.
- UDP, QUIC and DNS are not decrypted. Pinned or untrusted apps may show TLS
  warnings and are not bypassed.
- Releases are unsigned open-source community builds. Current Desktop is an
  unsigned Preview, not a signed stable release.

See [Gateway Beta](gateway-beta.md), [status](status.md),
[release checklist](release-checklist.md) and [licensing](legal/sing-box.md) for
the complete evidence and boundaries.

Use ProxyBot only on devices and networks you own or are authorized to test.
Captured traffic, private keys and certificates are sensitive.
