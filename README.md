# ProxyBot

[![Minimal CLI CI](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml/badge.svg)](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest CLI release](https://img.shields.io/github/v/release/mbpz/proxybot?filter=minimal-v*&label=cli)](https://github.com/mbpz/proxybot/releases)

ProxyBot is a lightweight MITM traffic debugger for mobile developers.

**Release status (current published CLI 2.1.1):** macOS arm64/x64 archives and
the Windows x64 ZIP are published in **`minimal-v2.1.1`** (GitHub Release
`ProxyBot CLI v2.1.1`, published 2026-12-26T03:49:54Z) with verified SHA-256
checksums. Hosted Minimal CLI CI run `51889312128` passed macOS and Windows;
tag release run `51890630390` completed successfully (one arm64 queue
cancellation followed by a same-job rerun); all 10 downloaded assets matched
their `.sha256` files and GitHub API digests. The previous `minimal-v2.0.0`
release remains published and unchanged. The earlier 2.0.1 candidate was never
published; the pushed `minimal-v2.1.0` tag is preserved but produced **no GitHub
Release** (release run `51887485377` had arm64 `macos-14` cancelled twice
before runner allocation and publish skipped). 2.1.1 supersedes both and fixes
the arm64 runner label. See [2.1.1 release notes](docs/status/2026-12-26-release-2.1.1.md).

Hosted CI and tag verification are not physical-device acceptance. Recorded
evidence: isolated local 2.1.1 upgrade 100/100 + fresh 32/32 (temp HOME/CA,
non-root; not external clean Mac/system keychain); real Mi 10 same-LAN explicit
proxy HTTP/HTTPS with Android user CA (Chrome succeeded; MIUI HTTPS limitation);
and a GitHub-hosted ephemeral macOS ARM64 VM root Gateway subset PASS=54/0 (not
physical Mac; interactive sleep/wake/Wi-Fi/CIDR/phone Gateway uncovered).
The external clean ARM64 published install and macOS System-keychain trust path
also passed on a disposable hosted VM: run `51904935024`, **PASS=87 FAIL=0**
(explicit HTTP/HTTPS, System-trusted SecureTransport capture, uninstall data/CA
retention and product purge certificate/admin-trust/data cleanup; not a physical
Mac). See [hosted clean-host evidence](docs/status/2026-12-26-min11-clean-host-validation.md).
Windows x64 physical (MIN-9) and macOS Intel (MIN-10) lanes were canceled by the
user because hardware is unavailable — not passed and not pending. Independent
physical-Mac interactive Gateway/signing checks remain open. The published
2.0.0 and 2.1.1 macOS archives are checksum-verified only: not Developer ID
signed and not notarized; see
[Signing and distribution status](#signing-and-distribution-status).

One CLI binary starts an explicit HTTP proxy, a local web UI, a locally generated
CA, and an optional Gateway Beta (TUN + sing-box) for full-device testing.

The active implementation is [`minimal/`](minimal/README.md): a small Rust CLI +
local web UI. Gateway Beta is available on macOS only.

> Authorized use only: TLS interception exposes sensitive traffic. Use ProxyBot
> only on devices, applications, and networks you own or are explicitly
> authorized to test. Never share captured payloads, private keys, certificates
> or access tokens.

## Modes

| Mode | Status | Device setup | Admin |
| --- | --- | --- | --- |
| HTTP proxy | **Supported / default** (macOS + real Mi 10 explicit-proxy evidence; Windows release + CI passed, physical-device lane Canceled — not passed) | Wi-Fi HTTP proxy `<computer>:8088` | No |
| Gateway Beta | macOS Beta | Wi-Fi gateway `<Mac>`, proxy off | Yes (TUN/pf) |

Gateway currently requires a user-supplied sing-box built with `-tags with_gvisor`;
it is **not bundled**. See [Gateway Beta](docs/gateway-beta.md).

## Requirements

- macOS (Apple Silicon or Intel) or Windows x64.
- No Rust/Node/Python toolchain needed for installation.
- Gateway additionally needs root and a compatible sing-box binary.

## Install

```bash
curl -fsSL https://github.com/mbpz/proxybot/releases/latest/download/install.sh | sh
proxybot --version
```

The installer verifies the archive SHA-256 and installs to `~/.local/bin` by
default. If that directory is not on `PATH`, add it:


```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
source ~/.zshrc
```

Other install paths:

```bash
# From a repository checkout
sh minimal/install.sh

# Pin a release
PROXYBOT_VERSION=2.1.1 sh minimal/install.sh

# Local build (no download)
sh minimal/dev-install.sh

# Custom prefix
PROXYBOT_PREFIX=/usr/local/bin sh minimal/install.sh
```

### Windows x64

The published 2.1.1 CLI release includes
`proxybot-min-x86_64-pc-windows-msvc.zip` and its `.sha256` asset. Download them,
verify with PowerShell `Get-FileHash`, then extract and run `proxybot.exe start`.
See [Windows installation](minimal/README.md#windows-x64) for the exact commands
and the distinction between hosted CI and physical-device acceptance.

## Signing and distribution status

- ProxyBot is MIT-licensed. Gateway Beta uses a separately installed,
  unmodified GPL-3.0 `sing-box`; ProxyBot does not bundle, redistribute or
  modify it. The operator supplies it and is responsible for GPL compliance.
  The documented validation baseline (v1.14.4) is not enforced as an exact
  runtime version; gateway startup checks the binary path and runs
  `sing-box check`. See [docs/legal/sing-box.md](docs/legal/sing-box.md) and
  [ADR-0014](docs/adr/0014-distribution-licensing-and-macos-signing.md).
- The published 2.0.0 and 2.1.1 macOS archives use the same checksum-verified
  workflow: they are **not Developer ID signed and not notarized**, and the release workflow contains no signing/notarization step.
  Gatekeeper behavior depends on download path, quarantine attributes and
  host/MDM policy. Before external or commercial distribution, complete code
  signing/notarization and qualified license review.

## Quick start: HTTP proxy

```bash
proxybot start
```

The CLI prints the values you need:

```text
Web UI          http://127.0.0.1:8899
Explicit proxy  <Mac LAN IP>:8088
CA page         http://<Mac LAN IP>:8090/
```

1. Put the test device on the same Wi-Fi and set its HTTP proxy to
   `<Mac LAN IP>:8088`.
2. On the device, open `http://<Mac LAN IP>:8090/` and install the ProxyBot CA.
3. iOS only: enable full trust under
   Settings → General → About → Certificate Trust Settings.
4. Open `https://example.com`; the request appears in the Live UI.

HTTP proxy needs no admin and does not change the Mac's routing. Install/trust
the CA only on test devices you control.

## Gateway Beta

Gateway sends a device's TCP traffic through a TUN interface, sing-box and
Hudsucker. It is a Beta path; keep the device on automatic networking when it is
not running.

Prerequisites: root, and a sing-box v1.14.4-compatible binary with gvisor support.
Pass it explicitly if it is not on `PATH`:

```bash
# terminal 1: ProxyBot must be running
proxybot start

# terminal 2: install a LaunchDaemon (explicit start only, no autostart)
sudo proxybot gateway install-service --singbox /path/to/sing-box

sudo proxybot gateway start
proxybot gateway status
```

On the device: Wi-Fi **gateway** = `<Mac LAN IP>`, HTTP proxy off, DNS may stay on
the router.

Stop/remove:

```bash
sudo proxybot gateway stop
sudo proxybot gateway uninstall-service
```

The old `start --gateway` and `gateway install|uninstall` pf paths are legacy and
unsupported. See [Gateway Beta](docs/gateway-beta.md) and
[status](docs/status.md) for limitations (UDP/QUIC direct, HTTP/80 identity
unknown, no sleep/Wi-Fi automatic reconfiguration, certificate pinning).

## Commands

```bash
proxybot start                 # HTTP proxy + web UI
proxybot gateway start         # Gateway Beta (root; sing-box required)
proxybot gateway stop
proxybot gateway status
proxybot uninstall             # prompts for data/CA removal
proxybot update                # download + verify + replace binary
proxybot list                  # full command reference with examples
proxybot --help                # core commands
```

`proxybot uninstall --purge --yes` removes user data and the verified ProxyBot CA
without prompting; it is destructive. System Keychain removal may require sudo;
iPhone profiles/trust are always manual.

## Data and CA

Default data directories:

```text
macOS:   ~/Library/Application Support/ProxyBot/
Windows: %LOCALAPPDATA%\ProxyBot\
  ca.key, ca.pem       local CA (never share)
  history.sqlite       captured requests
  rules/               app classification / passthrough rules
```

Use `--data-dir <dir>` (or `PROXYBOT_DATA_DIR`) to override; the TLS dashboard
shows the active `rules/passthrough.txt` path for the running process.

CA trust lives outside this directory, in macOS Keychain or an iOS profile.
Uninstalling the binary does not automatically revoke it.

## Update / uninstall

```bash
proxybot update                 # verify GitHub SHA-256, replace this binary
proxybot uninstall              # remove binary/share; prompt for data + CA
proxybot uninstall --purge --yes
```

## Status and limitations

- **Current release 2.1.1** is published for macOS arm64/x64 and Windows x64
  (tag `minimal-v2.1.1` -> `5eba36e`; release run `51890630390`; hosted CI
  `51889312128`; Pages `51889312113`). All 10 assets were downloaded and their
  SHA-256 values matched `.sha256` files and GitHub API digests. It contains the
  2.1 quality work, P1 stability/hardening fixes, and the macOS arm64
  `macos-latest` runner fix; macOS x64 keeps `macos-15-intel`.
- Historical published release 2.0.0 remains unchanged (`minimal-v2.0.0`).
  The pushed `minimal-v2.1.0` tag is preserved but has no GitHub Release
  (`51887485377`: arm64 `macos-14` cancelled twice before runner allocation,
  publish skipped). Gateway remains macOS Beta. Isolated local 0.1.13→2.1.1
  upgrade passed 100/100 and fresh 2.1.1+purge 32/32 (temp HOME/CA, non-root;
  not external clean Mac/system keychain); real Mi 10 explicit-proxy 2.1.1
  HTTP/HTTPS succeeded with Android user CA/Chrome (MIUI HTTPS limitation); the
  hosted ephemeral root VM non-interactive Gateway subset passed 54/0 (not a
  physical Mac); hosted clean ARM64 published-install/System-keychain trust
  passed `PASS=87/0` on disposable VM run `51904935024` (not a physical Mac).
  Windows physical (MIN-9) and Intel physical (MIN-10) lanes were canceled due
  unavailable hardware, not passed; interactive/physical-Mac Gateway and
  physical-Mac signing/Gatekeeper checks remain open.
- Explicit HTTP proxy is the supported Core mode and is verified on iPhone
  Safari/WeChat on macOS (2.0.0) and with the real Mi 10 on 2.1.1 (Chrome HTTPS
  with Android user CA; MIUI limitation). Windows x64 physical-device lane is
  canceled due unavailable hardware; not passed.
- Gateway Beta passed recorded lifecycle and two-device source-IP tests on
  macOS, but remains a Beta support claim. launchd manages explicit service
  lifecycle only; automatic network reconfiguration on Wi-Fi/IP change is out
  of scope. Exact ingress `connection_id` and shared-NAT multi-device attribution
  are deferred (ADR-0013).
- Published 2.0.0 and 2.1.1 macOS assets are unsigned/unnotarized;
  signing/notarization and clean external Mac Gatekeeper acceptance remain
  pending (ADR-0014).
- UDP/QUIC/DNS are not decrypted; TLS-pinned apps can refuse interception.
- HTTP/80 is MITM'd but its device identity remains unknown.
- `confidence=inferred` is not device authentication.
- launchd/sleep/Wi-Fi behavior is documented and tested for the current
  Supervisor; automatic network reconfiguration is out of scope.

See [docs/status.md](docs/status.md), [Gateway Beta](docs/gateway-beta.md), and
[release checklist](docs/release-checklist.md).

## Development

```bash
sh minimal/dev-run.sh start          # build + run HTTP proxy
sh minimal/dev-install.sh            # build + install ~/.local/bin
cargo test --manifest-path minimal/Cargo.toml
sh minimal/package.sh                # local release archive
sh minimal/rc-smoke-test.sh          # clean-install/HTTP/HTTPS/uninstall smoke
```

CI: `.github/workflows/minimal-ci.yml`; publishing:
`.github/workflows/minimal-release.yml` (tag push only) and manual non-publishing
trial builds: `.github/workflows/minimal-trial-build.yml`.

## Documentation

- [minimal/README.md](minimal/README.md) — CLI details
- [docs/status.md](docs/status.md) — verified/unsupported behavior
- [docs/gateway-beta.md](docs/gateway-beta.md) — Gateway Beta guide
- [docs/release-checklist.md](docs/release-checklist.md) — release gates
- [docs/adr/](docs/adr/README.md) — architecture decisions
- [docs/legal/sing-box.md](docs/legal/sing-box.md) — distribution, sing-box/GPL-3.0 and signing boundary

## License

ProxyBot is MIT-licensed. The Gateway Beta does not bundle, redistribute or
modify sing-box, which is GPL-3.0 and supplied separately by the operator;
ProxyBot's release archives are checksum-verified only and current macOS assets
are unsigned/unnotarized. See [LICENSE](LICENSE),
[minimal/THIRD_PARTY.md](minimal/THIRD_PARTY.md) and
[docs/legal/sing-box.md](docs/legal/sing-box.md).
