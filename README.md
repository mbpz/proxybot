# ProxyBot

[![Minimal CLI CI](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml/badge.svg)](https://github.com/mbpz/proxybot/actions/workflows/minimal-ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest CLI release](https://img.shields.io/github/v/release/mbpz/proxybot?filter=minimal-v*&label=cli)](https://github.com/mbpz/proxybot/releases)

ProxyBot is a lightweight MITM traffic debugger for mobile developers.

**Release status (latest published CLI 2.0.0; 2.1.1 candidate prepared, not yet
published):** macOS arm64/x64 archives and the Windows x64 ZIP are published in
`minimal-v2.0.0` with SHA-256 checksums. The **2.1.1** release candidate
(Cargo version 2.1.1) consolidates the 2.1 quality work with the P1 stability
fixes; the earlier 2.0.1 candidate was never published and is superseded. The
pushed **`minimal-v2.1.0`** tag is preserved but produced **no GitHub Release**:
release run `51887485377` passed validate, Windows x64 and macOS x64, but the
arm64 build with `macos-14` was cancelled twice before runner allocation and
publish was skipped. 2.1.1 supersedes it and fixes the arm64 runner label.
2.1.1 is not tagged or published yet, and hosted CI on the final version commit
is still pending. See [2.1.1 release notes](docs/status/2026-12-26-release-2.1.1.md).

The historical hosted CI run `41450530110` for the published 2.0.0 release passed
macOS/Windows tests, packaging, and Windows web UI/CA/HTTP proxy smoke checks.
It is 2.0.0 evidence; the final 2.1.1 version commit's hosted CI has not run yet,
and the pre-version-bump run `51883317657` on `1b13a9b` is not a substitute.
Real-device acceptance is recorded for macOS explicit-proxy and tested Gateway
paths; Windows x64 physical-device acceptance (proxy, CA trust, HTTPS, firewall
and uninstall), macOS Intel, and clean external-machine checks remain pending.
Hosted CI is not physical-device acceptance. The published 2.0.0 and prepared
2.1.1 macOS archives are checksum-verified only: not Developer ID signed and not
notarized; see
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
| HTTP proxy | **Supported / default** (macOS device-verified; Windows release + CI passed, physical-device acceptance pending) | Wi-Fi HTTP proxy `<computer>:8088` | No |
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
PROXYBOT_VERSION=2.0.0 sh minimal/install.sh

# Local build (no download)
sh minimal/dev-install.sh

# Custom prefix
PROXYBOT_PREFIX=/usr/local/bin sh minimal/install.sh
```

### Windows x64

The published 2.0.0 CLI release includes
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
- The 2.0.0 macOS archives and the prepared 2.1.1 candidate use the same
  checksum-verified workflow: they are **not Developer ID signed and not
  notarized**, and the release workflow contains no signing/notarization step.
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

- Release 2.0.0 is published for macOS arm64/x64 and Windows x64 (release run
  `41451429010`). Minimal CLI CI run `41450530110` passed macOS and Windows
  tests, packaging, and Windows server/CA/HTTP smoke; it is not device
  acceptance.
- **2.1.1 recovery candidate (prepared, not published):** version 2.1.1 includes
  the 2.1 quality work and P1 stability/hardening fixes and switches the macOS
  arm64 release/trial runner to supported `macos-latest`; macOS x64 keeps
  `macos-15-intel`. The pushed `minimal-v2.1.0` tag is preserved but unreleased
  (run `51887485377`: arm64 `macos-14` cancelled twice before runner, publish
  skipped). Hosted CI run `51883317657` passed macOS and Windows on pre-bump
  source `1b13a9b`; CI on the final 2.1.1 version commit, tag
  `minimal-v2.1.1`, Release assets and asset checksum verification are still
  pending. Gateway remains macOS Beta, and physical Windows/Intel/phone and
  root-isolated macOS checks for 2.1.1 are not done.
- Explicit HTTP proxy is the supported Core mode and is verified on iPhone
  Safari/WeChat on macOS. Windows x64 physical-device CA/HTTPS/firewall
  acceptance is still pending.
- Gateway Beta passed recorded lifecycle and two-device source-IP tests on
  macOS, but remains a Beta support claim. launchd manages explicit service
  lifecycle only; automatic network reconfiguration on Wi-Fi/IP change is out
  of scope. Exact ingress `connection_id` and shared-NAT multi-device attribution
  are deferred (ADR-0013).
- Published 2.0.0 and prepared 2.1.1 macOS assets are unsigned/unnotarized;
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
