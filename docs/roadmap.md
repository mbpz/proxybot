![ProxyBot logo](assets/brand/ProxyBot.svg)

# Product roadmap

This roadmap describes the product in user terms. It is not a dated release promise. Exact verification evidence, known gaps and platform support remain authoritative in [status](status.md) and the [release checklist](release-checklist.md).

## Product structure

ProxyBot has **two traffic modes** and **two product forms**.

| Layer | Choice | Job |
| --- | --- | --- |
| Mode | **HTTP proxy** | Send proxy-aware browser and app traffic to ProxyBot on the host |
| Mode | **Gateway** | Send ordinary IPv4 traffic to the host from an app or device that cannot use the HTTP proxy |
| Form | **Lite** | Run the host through a small CLI and browser UI |
| Form | **Desktop** | Operate the host through a native macOS app |

The mode answers “how does client traffic reach ProxyBot?” The form answers “how do I run ProxyBot on the host?” They are separate decisions. A product form does not create a third traffic mode.

## Available now

| User capability | Current state | What it is for |
| --- | --- | --- |
| **HTTP proxy mode** | **Supported core path** | Inspect proxy-aware browser and app requests without changing the client's IP, gateway or DNS |
| Live traffic workbench | Available | Find a request and inspect its method, URL, status, timing, headers and body when HTTPS inspection is allowed |
| HTTPS inspection | Available with client CA trust | View cleartext for apps that accept the public CA and do not pin certificates |
| WebSocket inspection | Available in the supported capture path | Review captured frames by host |
| History, HAR and cURL | Available with documented platform differences | Revisit or share captured evidence |
| Rules and passthrough | Available | Classify traffic and exclude certificate-pinned apps from interception |

Current published builds are **ProxyBot Lite 2.3.1** ([`minimal-v2.3.1`](https://github.com/mbpz/proxybot/releases/tag/minimal-v2.3.1)) and **ProxyBot Desktop 0.0.3 Preview 1** ([`desktop-v0.0.3-preview.1`](https://github.com/mbpz/proxybot/releases/tag/desktop-v0.0.3-preview.1)). Lite is available for macOS arm64/x64 and Windows x64. Desktop is a macOS arm64 unsigned community Preview. Both share the same product profile, CA, history and rules, with one writer at a time.

## Beta and Preview work

| Area | Current promise | What is still incomplete |
| --- | --- | --- |
| **Gateway mode** | macOS Beta fallback; ordinary Wi-Fi Gateway uses the transparent SingBox/TUN/pf path | It requires administrator rights and external GPL-3.0 `sing-box`, which ProxyBot does not bundle. Network changes still need explicit restart. Real-phone Gateway, interactive sleep/Wi-Fi/CIDR switching and physical-Mac coverage are not complete acceptance claims. |
| **Gateway coverage** | Inspects IPv4 TCP 80/443 HTTP/HTTPS forwarded through the host | UDP, QUIC, DNS, other ports, certificate-pinned apps and complete IPv6 inspection are outside the current coverage contract |
| **WireGuard transport** | Advanced/developer opt-in inside Gateway, currently RC | The client needs a WireGuard app/config/VPN. Physical iPhone, Android and desktop matrix evidence is incomplete. It is not a beginner flow and is not positioned as a third core mode. |
| **Desktop** | Unsigned macOS arm64 community Preview with the bundled Lite 2.3.1 sidecar | It is not a signed stable consumer release. Physical OS input/accessibility and privileged Gateway acceptance are not complete. |

These boundaries are part of the product contract. A Preview or Beta label means a normal user should be able to see what is ready and fall back to HTTP proxy when a prerequisite is missing.

## Next focus

The following are candidate areas, ordered by user value. They have no committed version or date.

1. **Make the two-mode path easier to trust.** Improve feedback and recovery around CA trust, Gateway readiness, changing networks and stopping a test. A failed or unknown Gateway check must continue to point back to HTTP proxy.
2. **Complete optional higher-confidence validation.** Physical-device Gateway and WireGuard coverage, longer-running sessions, sleep/wake and network-change scenarios remain candidates for future GA or broader support claims. Community Preview does not require them today.
3. **Harden Desktop from user feedback.** Fixes and clearer setup guidance have priority over adding more top-level surfaces. Windows runtime/package support, signed distribution and physical accessibility acceptance would need separate scoped work.
4. **Explore capture extensions later.** Rule actions, rewrite, mock, replay and add-on hooks remain backlog ideas. They are not part of the supported two-mode workflow described here.

An ingress adapter with stronger per-device or shared-NAT identity remains conditional on a concrete requirement. It is not scheduled.

## No current commitment

- No Gateway GA date or date for making Gateway the default.
- No commitment to bundle `sing-box` or redistribute it as part of ProxyBot.
- No promise to decrypt UDP, QUIC, DNS, pinned certificates or every application on a device.
- No promise of a Linux host package, Windows Desktop runtime or signed/notarized macOS build unless that work is separately approved and verified.
- No promise that every item in “Next focus” ships in the next release.

For release-by-release evidence, read [status](status.md), the [current release report](release-2.3.1-preview3.md) and the [release checklist](release-checklist.md). For use, start with the [user manual](manual.md).
