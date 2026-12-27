# ProxyBot

**A lightweight MITM traffic debugger for mobile developers.**

The latest **published** CLI is **2.1.1** as **`minimal-v2.1.1`** (GitHub Release
`ProxyBot CLI v2.1.1`, published 2026-12-26T03:49:54Z) for macOS arm64/x64 and
Windows x64 with verified SHA-256 checksums. **Source version 2.2.0 is prepared
for the upcoming `minimal-v2.2.0` unsigned community release** (includes Rust
WireGuard Gateway RC; Gateway remains Beta/legacy SingBox Beta default; physical
matrix incomplete; no Apple signing/notarization/Gatekeeper claim); tag/CI
publication is a supervisor action and has not occurred. All 10 release assets matched
`.sha256` files and GitHub API digests. Hosted CI run `51889312128` passed
macOS/Windows tests; Pages run `51889312113` succeeded. The previous
`minimal-v2.0.0` release remains published and unchanged. The earlier 2.0.1
candidate was never published; the pushed `minimal-v2.1.0` tag is preserved
but produced no GitHub Release (release run `51887485377`: arm64 `macos-14`
cancelled twice before runner allocation, publish skipped). 2.1.1 supersedes
it and fixes the arm64 runner label. See
`docs/status/2026-12-26-release-2.1.1.md`.

Hosted CI and tag verification are not physical-device acceptance. 2.1.1
evidence: isolated local 0.1.13→2.1.1 upgrade 100/100 + fresh 32/32 (temp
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
Published 2.1.1 predates the Rust WireGuard Gateway code; source version 2.2.0
(prepared for upcoming `minimal-v2.2.0`) and a current source/local unsigned
build are the Gateway RC path.

ProxyBot is one Rust CLI plus a local web UI. It starts an explicit HTTP proxy,
terminates TLS with a local CA, records HTTP/HTTPS/WebSocket traffic, and can
optionally run a Gateway Beta for full-device TCP testing.

!!! warning "Gateway Beta"

    Explicit HTTP proxy is the supported default. Gateway remains Beta; WireGuard
    is Release Candidate opt-in (`--transport wireguard`) and legacy SingBox Beta
    compatibility remains the default/fallback requiring root and a user-supplied
    sing-box (not bundled). Physical iPhone/Android/desktop WireGuard matrix is
    incomplete. See [Gateway Beta](gateway-beta.md) before enabling it.

!!! note "License and signing"

    ProxyBot is MIT-licensed. Gateway Beta uses a separately installed, unmodified GPL-3.0
    sing-box that ProxyBot does not bundle or modify; the operator supplies it and is responsible
    for GPL compliance. Published 2.0.0/2.1.1 and upcoming 2.2.0 community macOS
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

1. Set the test device Wi-Fi HTTP proxy to `<computer LAN IP>:8088`.
2. Open `http://<computer LAN IP>:8090/` on the device and install the CA.
3. iOS: enable full trust in Certificate Trust Settings.
4. Open `https://example.com`; the request appears in the local UI.

[Get started](getting-started.md){ .md-button .md-button--primary }
[Gateway Beta](gateway-beta.md){ .md-button }
[Current status](status.md){ .md-button }

## Modes

| Mode | Status | Device setup | Admin |
| --- | --- | --- | --- |
| HTTP proxy | **Supported / default** (macOS + real Mi 10 explicit-proxy evidence; Windows release + CI passed, physical-device lane Canceled — not passed) | Wi-Fi HTTP proxy `<computer>:8088` | No |
| Gateway Beta | macOS Beta; Rust WireGuard-first release artifact | WireGuard RC opt-in (`--transport wireguard`) or Wi-Fi gateway for SingBox Beta compatibility | WireGuard: no; SingBox: root/TUN/pf |

The HTTP proxy does not change host routing. On macOS, the Rust-native WireGuard
Release Candidate opt-in path needs no root/TUN/pf/sing-box; the explicit
SingBox Beta compatibility path uses TUN + pf + a separately installed GPL-3.0
sing-box binary with `-tags with_gvisor` (never bundled). Under the MIN-26
decision (ADR-0020) Gateway stays Beta, WireGuard stays RC opt-in, and the
legacy `gateway start` default remains SingBox Beta compatibility with explicit
`--transport singbox` fallback; no GA/default switch is claimed. Current source
source version 2.2.0 (prepared for upcoming `minimal-v2.2.0`) includes Gateway
RC; published 2.1.1 predates it. See [Gateway Beta](gateway-beta.md) and
[community release notes](gateway-release-notes.md).

## What it records

- HTTP and HTTPS request/response headers and bodies (up to 1 MiB per body).
- WebSocket frames.
- App/source classification from SNI/host rules.
- Gateway source metadata: `source_type`, `client_ip`, `peer_ip`,
  `identity_source`, `confidence`.

UDP/QUIC/DNS are **not** decrypted in this release. HTTP/80 identity remains
unknown, and certificate-pinned apps can refuse interception.

## Commands

The Gateway, update, and uninstall commands below are macOS only.

```bash
proxybot start                 # HTTP proxy + local web UI
proxybot gateway start         # Gateway Beta (root; sing-box required)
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
