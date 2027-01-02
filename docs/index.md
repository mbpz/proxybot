![ProxyBot logo](assets/brand/ProxyBot.svg)

# ProxyBot

**Inspect HTTP/HTTPS requests from phones and computers through one host computer.** The client installs no ProxyBot app. It trusts the public certificate and uses its normal network settings.

[Open the user manual](manual.md){ .md-button .md-button--primary }
[Compare the two modes](#two-modes){ .md-button }

!!! tip "Choose this first"
    Use **HTTP proxy mode** first. Switch to **Gateway mode** only when the target app ignores its HTTP proxy setting. Gateway is a macOS Beta fallback, not a more complete replacement.

## Two modes

The mode determines how a client sends traffic to ProxyBot.

| | **HTTP proxy mode** | **Gateway mode** |
| --- | --- | --- |
| What it does | Sends browser or proxy-aware app requests to ProxyBot on the host | Sends ordinary IPv4 traffic to the host by making it the client's default gateway |
| What to change on the client | Set the HTTP proxy; keep IP, gateway and DNS automatic | Set a manual IPv4 gateway; turn the HTTP proxy off |
| Use it when | Testing a website, API, mobile app or WebSocket; the app follows the proxy setting | The target app is missing from HTTP proxy capture, the device has no proxy option, or several apps must follow one gateway route |
| Host requirements | Lite on macOS or Windows, or Desktop on macOS | Currently macOS only, in Beta: administrator rights, TUN/pf and external `sing-box` |
| Status | **Recommended core mode** | **Fallback Beta** |

Gateway currently inspects IPv4 TCP 80/443 HTTP/HTTPS carried through the host. UDP, QUIC, DNS and other traffic is forwarded without inspection. HTTPS decryption in either mode also requires the client to trust ProxyBot's public CA and the app to accept user-installed CAs without certificate pinning.

## Product forms

The product form determines how you start and operate the host. Choose one; Lite and Desktop do not depend on each other.

| Form | Best for | Current host platform |
| --- | --- | --- |
| **ProxyBot Lite** | A small CLI + browser UI; terminal workflows | macOS arm64/x64 and Windows x64, CLI 2.3.1 |
| **ProxyBot Desktop** | A native app with Traffic, Devices, Gateway and Setup pages | macOS arm64, Desktop 0.0.2 Preview 3, unsigned Preview |

Both forms share the CA, history, rules and profile. Only one can use that profile at a time. Desktop includes its engine and Gateway control component, so installing Lite beside it is unnecessary.

## What it helps you do

- **Find a failed request:** see the method, URL, status, timing and decrypted request/response in Traffic.
- **Inspect HTTPS or WebSocket traffic:** view headers, bodies and frames when CA trust and the app's certificate policy allow it.
- **Keep evidence:** review capture history, export HAR, or copy a captured request as cURL.
- **Focus on one app:** classify traffic with rules and exclude certificate-pinned apps from interception.

## First test

1. **Install one host form.** Keep the host and client on the same Wi-Fi/LAN.
2. **Start the host.** Note its LAN IP and the HTTP proxy port, normally `8088`.
3. **Trust the public CA on the client.** Open `http://<Host IP>:8090/` and install only `proxybot-ca.crt`; plain HTTP tests can skip this.
4. **Use HTTP proxy mode first.** Set the client proxy to `<Host IP>:8088`, leaving IP, gateway and DNS automatic. Use the Gateway procedure only if the app remains invisible.
5. **Verify and restore.** Open `https://example.com`; the request must appear in Traffic or the Lite browser UI. Then turn the proxy off or restore DHCP, and stop the host service.

The [user manual](manual.md) gives the exact steps for Android, iPhone/iPad, Windows, macOS and Linux in both modes.

## Support boundary

HTTP proxy is the supported core mode. Gateway is a macOS Beta that depends on administrator/TUN/pf support and an operator-installed GPL-3.0 `sing-box`; ProxyBot does not bundle it. WireGuard is an advanced experimental transport inside Gateway and is outside the ordinary user flow.

Published builds are unsigned open-source community artifacts. Desktop is a Preview, and macOS packages are not Developer ID signed or notarized. Linux is a supported client platform here; there is no Linux host package in the current release.

Use ProxyBot only on devices, applications and networks you own or are authorized to test. See the [roadmap](roadmap.md), [status](status.md) and [release checklist](release-checklist.md) for evidence and detailed limits.
