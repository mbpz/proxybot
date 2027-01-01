# ProxyBot

**A lightweight MITM traffic debugger for mobile developers.**

The latest **published** CLI is **2.3.0** as **`minimal-v2.3.0`** (GitHub Release
`ProxyBot CLI v2.3.0`, published 2027-01-01T06:58:33Z; annotated tag
`minimal-v2.3.0` -> `b2e2b32`) for macOS arm64/x64 and Windows x64 with unsigned
community artifacts, checksums, install/uninstall, release manifest and unsigned
status reports. It includes M1 per-class L3/L4 observation, payload-free flow
evidence, shared Lite/Desktop profile inputs and the Rust WireGuard Gateway
Release Candidate opt-in;
Gateway remains Beta/legacy SingBox Beta default; physical matrix is incomplete;
no Apple signing/notarization/Gatekeeper claim is made. The separate
`desktop-v0.0.2-preview.2` (published 2027-01-01T07:01:35Z) is the current
unsigned Desktop prerelease and bundles the same-commit Lite 2.3.0 sidecar.
Historical **2.1.1**
(`minimal-v2.1.1` -> `5eba36e`, published 2026-12-26T03:49:54Z) predates the
Gateway code and remains unchanged; its 10 assets matched `.sha256` and GitHub
API digests, hosted CI run `51889312128` passed macOS/Windows tests, Pages run
`51889312113` succeeded. `minimal-v2.0.0` remains published/unchanged; the
pushed `minimal-v2.1.0` tag has no GitHub Release (release run `51887485377`:
arm64 `macos-14` cancelled before allocation). See
`docs/status/2026-12-26-release-2.1.1.md` for historical 2.1.1 evidence.

Hosted CI and tag verification are not physical-device acceptance. Historical
2.1.1 evidence: isolated local 0.1.13→2.1.1 upgrade 100/100 + fresh 32/32 (temp
HOME/CA, non-root; not external clean Mac/system keychain); real Mi 10 same-LAN
explicit proxy HTTP/HTTPS with Android user CA/Chrome (MIUI HTTPS limitation;
not Gateway phone path); GitHub-hosted ephemeral macOS 26.7.3 ARM64 VM root
Gateway subset PASS=54/0 (not physical Mac; interactive sleep/wake/Wi-Fi/CIDR/
phone Gateway uncovered). Windows x64 physical (MIN-9) and macOS Intel (MIN-10)
lanes were canceled due unavailable hardware — not passed and not pending.
Hosted clean ARM64 VM run `51904935024` passed published-install and macOS
System-keychain trust/uninstall cleanup (**PASS=87/0**, not a physical Mac);
interactive physical-Mac Gateway remains uncovered. Open-source community
policy (ADR-0020): Apple Developer ID signing/notarization/Gatekeeper are no
longer release blockers or claimed; published and future community macOS
archives are checksum-verified **unsigned / not Developer ID signed / not
notarized** (arm64 linker ad-hoc signature may exist; not Apple signing).
Historical 2.1.1 predates the Rust WireGuard Gateway code; published
`minimal-v2.3.0` (source version 2.3.0), current source and the Preview 2
sidecar are the current Gateway RC path.

ProxyBot is one Rust CLI plus a local web UI. It starts an explicit HTTP proxy,
terminates TLS with a local CA, records HTTP/HTTPS/WebSocket traffic, and can
optionally run a Gateway Beta for full-device TCP testing.

!!! warning "Gateway Beta"

    Explicit HTTP proxy is the supported default. Ordinary **Wi-Fi-only** gateway
    mode is only the transparent SingBox/TUN/pf path (on tested Xiaomi/MIUI
    Android 13: Wi-Fi details → IP settings → Static with an unused same-subnet
    phone IP, Router/Gateway = Mac LAN IP, DNS = router/DHCP value, HTTP proxy =
    Off and VPN = Off; restore DHCP/Automatic after testing), requiring macOS
    root/TUN/pf and a separately installed GPL-3.0 sing-box (not bundled;
    ProxyBot does not self-elevate). Explicit HTTP proxy needs only a manual
    HTTP proxy and keeps DHCP/Automatic.
    WireGuard is a VPN protocol and an explicit advanced/developer opt-in — **not**
    a Wi-Fi-only gateway; it requires a WireGuard client/config/VPN on the phone.
    Ordinary onboarding never requires a WireGuard client or VPN app. Physical
    iPhone/Android/desktop WireGuard matrix is incomplete. See
    [Gateway Beta](gateway-beta.md) and ADR-0021 before enabling it.

!!! note "License and signing"

    ProxyBot is MIT-licensed. Gateway Beta uses a separately installed, unmodified GPL-3.0
    sing-box that ProxyBot does not bundle or modify; the operator supplies it and is responsible
    for GPL compliance. Published 2.0.0/2.1.1/2.2.0/2.3.0 community macOS
    archives are checksum-verified **unsigned / not Developer ID signed / not
    notarized**; no Apple signing/Gatekeeper acceptance is claimed (arm64 linker
    ad-hoc signature is not Apple signing). Gatekeeper behavior depends on download
    path and host policy. See [distribution/GPL boundary](legal/sing-box.md),
    ADR-0014 and ADR-0020 before bundling/modifying/commercial distribution.

## Start here

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot start
```

Then:

1. In the local Web UI **Setup** tab, scan the **public CA QR code** with the
   phone camera to open the public CA page (`http://<computer LAN IP>:8090/`),
   tap **Download CA certificate**, then manually install/trust `ca.crt` (iOS:
   profile + Certificate Trust Settings; Android tested path on Xiaomi/MIUI
   Android 13: Settings → Security → More security settings → Encryption &
   credentials → Install a certificate → CA certificate, then user CA under
   Trusted credentials → User; other OEM menus may differ). Only transfer
   public `ca.crt`; never `ca.key`/keys.
2. Change only the phone's Wi-Fi settings: set the phone Wi-Fi HTTP proxy to
   `<computer LAN IP>:8088` (leave Router/Gateway and DNS unchanged and keep IP
   settings on DHCP/Automatic), or use the optional macOS Beta Wi-Fi-only
   transparent Gateway: on tested Xiaomi/MIUI Android 13 open Wi-Fi details → IP
   settings → Static, enter an unused same-subnet phone IP, set Router/Gateway =
   Mac LAN IP, DNS = the router/DHCP value, HTTP proxy = Off and VPN = Off;
   restore DHCP/Automatic after testing (root/TUN/pf + external GPL-3.0
   sing-box required; see [Gateway Beta](gateway-beta.md)).
3. Open `https://example.com`; the request appears in the local UI. A TLS-only
   row does not prove HTTPS decryption.
4. Clean up by restoring the phone Wi-Fi HTTP proxy to Off/Automatic (and DHCP
   plus automatic Router/Gateway after Gateway). If Xiaomi/MIUI still sends
   network validation/traffic to an old proxy after the proxy is set to
   Off/None (toggling Wi-Fi may not clear it), reboot the phone and confirm
   normal browsing before treating cleanup as complete; do not disable TLS
   security warnings.

[Get started](getting-started.md){ .md-button .md-button--primary }
[Gateway Beta](gateway-beta.md){ .md-button }
[Current status](status.md){ .md-button }

## Modes

| Mode | Status | Device setup | Admin |
| --- | --- | --- | --- |
| HTTP proxy | **Supported / default** (macOS + real Mi 10 explicit-proxy evidence; Windows release + CI passed, physical-device lane Canceled — not passed) | Wi-Fi HTTP proxy `<computer>:8088` | No |
| Wi-Fi-only Gateway (transparent SingBox/TUN/pf) | macOS Beta; ordinary Wi-Fi-only gateway path | Tested Xiaomi/MIUI Android 13: Wi-Fi details → IP settings → Static, same-subnet phone IP, Router/Gateway = Mac LAN IP, DNS = router/DHCP value, HTTP proxy = Off, VPN = Off; restore DHCP/Automatic after testing | Yes: macOS root/TUN/pf + separately installed GPL-3.0 sing-box (not bundled) |
| Advanced/developer WireGuard VPN opt-in | macOS; **NOT Wi-Fi-only** (requires WireGuard client/config/VPN) | Phone WireGuard client + imported config/QR + VPN tunnel | No root/TUN/pf/sing-box |

The HTTP proxy does not change host routing. Ordinary Wi-Fi-only gateway mode is
only the transparent SingBox/TUN/pf path, using TUN + pf + a separately
installed GPL-3.0 sing-box binary with `-tags with_gvisor` (never bundled;
ProxyBot does not self-elevate). WireGuard is a VPN protocol, not a Wi-Fi-only
gateway, and remains an explicit advanced/developer opt-in. Under ADR-0020
Gateway stays Beta with the SingBox default/fallback; under ADR-0021 ordinary
onboarding never requires WireGuard or a VPN client, and the certificate flow is
public CA QR → public CA page → download `ca.crt` → manual install/trust. See
[Gateway Beta](gateway-beta.md) and [community release notes](gateway-release-notes.md).

## What it records

- HTTP and HTTPS request/response headers and bodies (up to 1 MiB per body).
- WebSocket frames.
- App/source classification from SNI/host rules.
- Gateway source metadata: `source_type`, `client_ip`, `peer_ip`,
  `identity_source`, `confidence`.
- Gateway M1 per-class L3/L4 observations and payload-free flow evidence.

UDP/QUIC/DNS are **not** decrypted in this release. Conditional HTTP(S)/WSS
cleartext requires user-CA trust and no pinning; pinned or untrusted traffic is
metadata-only. HTTP/80 identity may remain unknown.

## Commands

The Gateway, update, and uninstall commands below are macOS only.

```bash
proxybot start                 # HTTP proxy + local web UI
proxybot gateway start --transport singbox  # Wi-Fi-only Gateway Beta (root + external sing-box)
proxybot gateway stop
proxybot gateway status
proxybot uninstall             # prompt for data/verified CA removal
proxybot update                # download, verify, replace binary
proxybot list                  # full command reference
```

## Documentation

- [Getting started](getting-started.md)
- [Gateway Beta](gateway-beta.md)
- [Status and limitations](status.md)
- [Architecture](architecture.md)
- [Release checklist](release-checklist.md)
- [Architecture decisions](adr/README.md)
- [sing-box licensing](legal/sing-box.md)

Use ProxyBot only on devices and networks you own or are authorized to test.
Captured traffic, CA keys and tokens are sensitive.
