<p align="center">
  <img src="brand/ProxyBot.svg" width="104" height="104" alt="ProxyBot logo">
</p>

# ProxyBot

**English** | [简体中文](README.zh-CN.md)

**Inspect HTTP/HTTPS requests from phones, tablets and computers through one host computer.** A tested device installs no ProxyBot app: it downloads the public certificate and changes its normal network settings.

[Get started](docs/manual.md) · [Two modes](#two-modes) · [Product forms](#product-forms) · [Roadmap](docs/roadmap.md) · [Latest releases](https://github.com/mbpz/proxybot/releases)

> Use ProxyBot only on applications, devices and networks you own or are authorized to test. Captured traffic, certificate private keys and access tokens are sensitive.

## Two modes

A mode determines how a client sends traffic to ProxyBot. **Try HTTP proxy mode first. Use Gateway mode only when the target app does not send requests through the explicit proxy.**

| | **HTTP proxy mode** | **Gateway mode** |
| --- | --- | --- |
| Problem it solves | Lets a browser or proxy-aware app send requests to ProxyBot on the host | Sends ordinary IPv4 traffic from an app that ignores proxy settings to the host |
| What changes on the client | Set only the HTTP proxy; keep IP, gateway and DNS automatic | Make the host the IPv4 gateway; turn the proxy off |
| Typical use | Debug websites, APIs, mobile apps or WebSocket traffic; verify requests from a phone or computer | A target app is absent from HTTP proxy capture; a device has no proxy setting; inspect multiple apps on one test device that follow its gateway route |
| Main prerequisites | Host and client share a Wi-Fi/LAN; the app follows its proxy setting | Currently a macOS host only, in Beta; administrator rights, external `sing-box`, and a client whose default gateway can be changed |
| Current position | **Recommended and supported core mode** | **Fallback macOS Beta** |

Gateway is not an upgraded HTTP proxy and does not reveal everything on a device. It currently inspects IPv4 TCP 80/443 HTTP/HTTPS forwarded through the host. UDP, QUIC, DNS and other traffic is forwarded without decryption. Apps that pin certificates or reject user-installed CAs may still refuse HTTPS inspection.

### What it helps you do

- **Find failed requests:** inspect the method, URL, status, timing, and decrypted request and response in Traffic.
- **Inspect HTTPS and WebSocket traffic:** view HTTP/HTTPS headers and bodies and WebSocket frames when the client trusts ProxyBot's public CA and the app allows it.
- **Keep and share evidence:** review SQLite history, export HAR, or copy a captured request as cURL.
- **Reduce noise:** classify apps by domain suffix and put certificate-pinned apps in a passthrough list.

## Product forms

A product form determines how you start and operate ProxyBot on the host. **Choose either one; Lite and Desktop do not need to be installed together.**

| Product form | Choose it when | Current release and host platforms |
| --- | --- | --- |
| **ProxyBot Lite** (CLI + browser UI) | You prefer the terminal or use Windows; you want a small standalone host program | [CLI 2.3.1](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1); macOS arm64/x64 and Windows x64 |
| **ProxyBot Desktop** (native desktop app) | You want to operate Traffic, Devices, Gateway and Setup directly in a macOS app | [Desktop 0.0.3 Preview 1](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.3-preview.1); macOS arm64, unsigned Preview |

On macOS either form provides the ordinary HTTP proxy workflow; Gateway Beta still has the host and dependency requirements above. Desktop includes its engine and Gateway control component, so it needs no separate Lite install. Both forms use the same CA, history, rules and profile, but only one can own that profile at a time.

## Short path for a first test

1. **Install one product form on one host computer.** Put the phone or other client computer on the same Wi-Fi/LAN as that host.
2. **Start the host and note its IP address.** HTTP proxy normally uses port `8088`; the public CA page uses `http://<Host IP>:8090/`.
3. **Trust the public CA on the client.** Install only the downloaded `proxybot-ca.crt`; never copy or share `ca.key`. Plain HTTP tests can skip this step.
4. **Choose one mode.** Configure HTTP proxy on the client first; use Gateway from the guide only if the target app does not appear.
5. **Open `https://example.com` to verify.** Success means the request appears in Traffic or the browser control page. Restore the client settings and stop the host service when the test ends.

The **[ProxyBot user manual](docs/manual.md)** contains the install commands, exact Android, iPhone/iPad, Windows, macOS and Linux settings, and stop/restore steps. It explains the two modes first and then gives each mode its own procedure.

## Current status and limits

- **HTTP proxy mode is the supported core path.** Lite runs on macOS arm64/x64 and Windows x64; current Desktop is a macOS arm64 Preview. Windows x64 has build and release verification but no physical-device acceptance claim yet.
- **Gateway mode is a macOS Beta.** Ordinary Wi-Fi Gateway requires administrator rights, TUN/pf and an operator-installed GPL-3.0 `sing-box`. ProxyBot does not bundle it, and Desktop does not self-elevate. WireGuard is an advanced experimental opt-in inside Gateway, not a third mode or a beginner path.
- **HTTPS cleartext is conditional.** The client must trust ProxyBot's CA and the app must allow user-installed CAs and not pin certificates. ProxyBot does not bypass certificate checks.
- **Published builds are unsigned open-source community builds.** Desktop is currently an unsigned Preview; macOS packages are not Developer ID signed or notarized. Linux is supported here as a client platform; no Linux host package is currently published.

See the [roadmap](docs/roadmap.md), [status](docs/status.md) and [release checklist](docs/release-checklist.md) for evidence and exact support boundaries rather than product guidance.

## Go deeper

- [User manual](docs/manual.md): the complete path from choosing a mode to restoring a client and host.
- [Roadmap](docs/roadmap.md): what works now, what remains Beta, and what is not a commitment.
- [Gateway Beta reference](docs/gateway-beta.md): compatibility, traffic coverage, WireGuard and administrator operations.
- [Lite guide](minimal/README.md) and [Desktop guide](desktop/README.md): implementation and runtime details for each product form.
- [Product documentation site](https://mbpz.github.io/proxybot/): English and Chinese guides and release references.

## Development and verification

Local release packaging is not part of the normal workflow. Run the relevant lightweight tests for a change:

~~~bash
cargo test --locked --manifest-path minimal/Cargo.toml
~~~

Release binaries, archives and checksum files are produced only by CI under `.github/workflows/`. See [CLAUDE.md](CLAUDE.md) for repository rules, the source map and platform boundaries.

## License

ProxyBot is released under the [MIT License](LICENSE). Gateway Beta uses a separately installed, unmodified GPL-3.0 `sing-box`; this repository does not bundle or redistribute it. See [licensing](docs/legal/sing-box.md).
