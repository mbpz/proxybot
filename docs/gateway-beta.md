# Gateway (Wi-Fi-only transparent Beta; WireGuard advanced opt-in)

New to ProxyBot? Start with the [user manual](manual.md). This page is the
detailed compatibility and administrator reference for Gateway mode, after
HTTP proxy mode has been tried and the prerequisites are understood.

Gateway is the macOS Beta feature that routes a test device's TCP traffic into
ProxyBot. Per [ADR-0021](adr/0021-wifi-only-gateway-and-ca-onboarding.md),
there are two explicitly separated paths:

| Backend | Label | How to select | Phone setup | Requirements |
| --- | --- | --- | --- | --- |
| Transparent SingBox/TUN/pf | **Wi-Fi-only Gateway Beta** (ordinary path) | `proxybot gateway start --transport singbox` or the unchanged default `proxybot gateway start` | Tested Xiaomi/MIUI Android 13: Wi-Fi details → IP settings → Static, same-subnet phone IP, Router/Gateway = Mac LAN IPv4, DNS = router/DHCP value, HTTP proxy = Off, VPN = Off; restore DHCP/Automatic after testing | macOS root/TUN/pf + separately installed, unmodified GPL-3.0 sing-box built with `-tags with_gvisor` (not bundled) |
| Rust-native WireGuard | **Advanced/developer VPN opt-in — NOT Wi-Fi-only** | `proxybot gateway start --transport wireguard` (explicit only) | Phone must run a WireGuard client, import a peer config/QR, and enable a VPN tunnel | None of root/TUN/pf/launchd/external sing-box |

**WireGuard is a VPN protocol, not a Wi-Fi-only gateway.** Setting only phone
Wi-Fi Router/Gateway or HTTP proxy fields cannot establish a WireGuard
handshake or tunnel. The ordinary UI/onboarding must not offer WireGuard as a
Wi-Fi-only gateway; it stays an explicit advanced/developer opt-in outside
ordinary steps.

The default `gateway start` backend remains the transparent SingBox/TUN/pf path
(**Beta**); the MIN-26 decision (ADR-0020) keeps WireGuard opt-in and explicit
SingBox fallback/rollback with no GA/default switch. The two backends share one
engine-owned host-wide lease and can never run in parallel for one Gateway
instance. Explicit HTTP proxy remains the default and safest workflow.

## Public CA onboarding (unified scan → download → manual install)

Ordinary onboarding changes only the phone's Wi-Fi settings and never requires a
WireGuard client or VPN app. In the local Web UI **Setup** tab, the app shows a
public CA QR code encoding the public CA page (`http://<LAN IP>:<ca_port>/`).
The phone scans the QR with its camera → opens the public CA page → taps
**Download CA certificate** (`ca.crt`) → installs and trusts it **manually**:

- iOS: Settings → General → VPN & Device Management → install the profile;
  then Settings → General → About → Certificate Trust Settings → full trust for
  “ProxyBot Local CA”.
- Android (tested path on Xiaomi/MIUI Android 13; other OEM menus may differ):
  Settings → Security → More security settings → Encryption & credentials →
  Install a certificate → CA certificate; confirm “ProxyBot Local CA” under
  Trusted credentials → User. Android 7+ user CAs only apply to clients that honor
  them; MIUI/OEM browsers, system tools and certificate-pinned apps may still
  warn or fail. Do not disable security warnings or root the phone.
- Transfer only public `ca.crt`. Never share `ca.key`, private keys, WireGuard
  peer configs/QRs or handoff secrets.

Lite's `serve_ca_page` listener serves only `GET /` (these instructions and
download) and `GET /ca.crt` (public certificate with download disposition/type)
on the configured LAN/CA port; it never serves `ca.key`, arbitrary files or
directory traversal and releases the port on shutdown.

## Wi-Fi-only transparent Gateway prerequisites and start

- macOS with **root/admin** privileges for TUN/pf/sing-box supervision
  (`sudo proxybot gateway start ...` or an operator-installed LaunchDaemon;
  ProxyBot does not self-elevate).
- ProxyBot running on `127.0.0.1:8088` (start it as the normal user first).
- A separately installed, unmodified **GPL-3.0 sing-box** v1.14.4-compatible
  binary built with `-tags with_gvisor`. ProxyBot does **not** bundle, link,
  redistribute or modify it; operator GPL compliance and installation are the
  operator's responsibility. Exact version/revision/build tags are a validation
  baseline, not enforced at runtime (startup checks the path and runs
  `sing-box check`).
- Run `proxybot gateway doctor` first; `BLOCKED`, `WARN` and `UNKNOWN` checks
  are not "ready". If the phone/OS cannot set a Wi-Fi gateway address, or the
  Mac backend is unavailable, fall back to the explicit HTTP proxy with an
  honest explanation—do not claim Gateway is ready.

```bash
# terminal 1 (normal user)
proxybot start

# terminal 2: read-only availability probe, then root transparent gateway
proxybot gateway doctor
sudo proxybot gateway start --transport singbox
# the unchanged default also selects the same Wi-Fi-only transparent backend:
# sudo proxybot gateway start
# or with QUIC fallback policy / per-device identity routing:
sudo proxybot gateway start --block-quic
sudo proxybot gateway start --devices minimal/examples/devices.json
```

On the tested Xiaomi/MIUI Android 13 phone, open Wi-Fi details → **IP settings →
Static**, enter an unused same-subnet phone IP, set **Router/Gateway** to the
Mac's reachable LAN IPv4, set **DNS** to the value previously issued by the
router/DHCP, and set **HTTP proxy = Off** and **VPN = Off** (other Android menus
may differ). Phone-side setup needs no root/ADB and no router change. After
testing, restore IP settings to **DHCP/Automatic** and confirm networking
recovers. The explicit HTTP proxy needs only a manual HTTP proxy and keeps
DHCP/Automatic. Leave Wi-Fi on automatic when the gateway is not running.
`gateway start` waits for a real `running`
state, writes `/tmp/proxybot-gateway/state.json`, and logs under
`/tmp/proxybot-gateway/instances/<instance>/`.

## Advanced/developer WireGuard VPN opt-in (not Wi-Fi-only)

**Advanced/developer only.** WireGuard requires a WireGuard client on the phone,
an imported one-time peer config/QR, and an active VPN tunnel; setting only
phone Wi-Fi Router/Gateway or HTTP proxy fields cannot establish it. This path
is out of ordinary Wi-Fi-only onboarding. When explicitly selected it does not
require root, TUN/pf, launchd or sing-box.

```bash
proxybot start                       # terminal 1, normal user
proxybot gateway peer add "Phone" --qr terminal --state <wg-state.json>
proxybot gateway start --transport wireguard --wg-state <wg-state.json>
proxybot gateway status
proxybot gateway stop
proxybot gateway doctor --transport wireguard
```

On the phone import the one-time WireGuard config/QR into a WireGuard client
and enable its VPN tunnel. Its policy is fail-closed (IPv4 TCP/80 and TCP/443
captured, UDP/53 relayed to the configured upstream, other UDP including QUIC
blocked/uninspected, IPv6 blocked). `--block-quic` is unsupported for WireGuard
and rejected rather than reported as direct. The default `gateway start` is not
switched to WireGuard; it remains the transparent SingBox path. Use
`<data-dir>/wireguard/peers.json` consistently for peer state and `--wg-state`
if you override it; stopping the Gateway restores device networking and
releases the backend lease. If a WireGuard start fails, run `proxybot gateway
stop`, check `proxybot gateway status` / `gateway doctor`, and fall back to
explicit HTTP proxy or the Wi-Fi-only transparent gateway. Published
`minimal-v2.3.0` assets (unsigned community build, 2027-01-01) include this
Rust WireGuard Gateway RC code plus the M1 per-class L3/L4 observation and
payload-free flow-evidence foundations; historical `minimal-v2.2.0` and
`minimal-v2.1.1` remain unchanged (see release notes).

## Compatibility doctor

```bash
proxybot gateway doctor
proxybot gateway doctor --transport wireguard --wg-state <FILE>
proxybot gateway doctor --transport singbox --singbox <PATH>
```

The engine produces a typed, non-printing report (the CLI only renders it):
effective backend and maturity, lease occupancy and legacy state, root/TUN/pf,
external sing-box availability (stat only, never executed), version/build-tag
`UNKNOWN` hints, advanced WireGuard VPN prerequisites, policy toggle consistency and
migration/rollback hints. `UNKNOWN` is never shown as success; the doctor
does not start/stop a backend or create TUN/pf state and never prints secrets
or executes user paths.

## Status and stop

```bash
proxybot gateway status
sudo proxybot gateway stop
```

The local Web UI (`proxybot start`, then open the printed URL) has **Setup**
and **Gateway** tabs. Setup presents the public CA QR/manual-install flow,
Wi-Fi-only explicit HTTP proxy and transparent SingBox Gateway guidance with
read-only availability checks (`/api/gateway/doctor` backed by the engine
`compatibility_doctor`), and a separate advanced/developer WireGuard VPN
opt-in section (not Wi-Fi-only). The Gateway tab shows current transport
(Wi-Fi-only transparent SingBox or advanced WireGuard), health, listening
endpoint, peer handshake/RX/TX/errors, typed traffic policy, real
counters/freshness, and a timestamped health timeline. The Device registry keeps
WireGuard-confirmed vs TUN-inferred/unknown identity labels with
rename/revoke/delete management. The UI is read-only for gateway processes and
never generates or displays one-time WireGuard private keys; peer
add/QR/start/status/stop remain CLI guidance. No physical-device validation is
claimed by the UI.

`stop` signals the supervisor and restores pf/forwarding. Repeated stop is
idempotent. If the supervisor was killed, stop recovers stale state and only
kills an orphan sing-box whose command still references this instance's config.

On the phone, restore Wi-Fi HTTP proxy to Off/Automatic and, if Gateway was
used, IP settings to DHCP/Automatic and Router/Gateway to Automatic. **MIUI
stale-proxy cache:** if Xiaomi/MIUI still sends network validation or traffic
to an old proxy after the Wi-Fi proxy is set to Off/None (toggling Wi-Fi may not
clear it), reboot the phone to clear the cached proxy, then confirm normal
browsing before treating cleanup as complete. Do not disable or bypass TLS
security warnings.

## Traffic coverage contract (MIN-86 / ADR-0022)

The product owner accepted **option M1** for the capture layer on 2026-12-31
(WP0 resolved): in-scope internet-bound traffic sent to the ProxyBot Wi-Fi-only
gateway must have at least L3/L4 packet/flow metadata; HTTP/HTTPS plaintext is
available only when the client trusts the user CA and does not pin; pinned/E2E
traffic is metadata-only. Cellular, same-LAN, multicast/broadcast, traffic to a
VPN endpoint and traffic that never reaches the gateway are explicit scope
exclusions unless separate device management is accepted. IPv6 bypass remains
a gap to close, not an exclusion.

M1 is not a full-plaintext authorization and “HTTP 443 succeeded” is not
evidence that all traffic passed. **No real L3/L4 packet/flow collector is
implemented yet.** `crates/proxybot-core/src/flow.rs` defines the payload-free
WP2 evidence schema (unknown defaults, `Option<u64>` counters, freshness and a
bounded in-memory buffer), but nothing in the running Gateway or UI status
feeds it. The existing status policy and counters below still describe routes,
handoff counters and known gaps only; they must not be read as proof that
all-traffic capture is complete. Current SingBox/TUN/pf, WireGuard, MITM and
status behavior is otherwise unchanged by this decision.

## Observability

- HTTPS requests: MITM, `client_ip` only when trusted metadata exists.
- HTTP/80: MITM, identity unknown.
- UDP/DNS (sing-box mode): direct and uninspected by default; not decrypted or
  represented as HTTP. `--block-quic` rejects UDP/443 at the sing-box route
  layer (reported as `quic=blocked/uninspected`, never direct) to test TCP
  fallback; it is not a promise that every app falls back. Sing-box per-class
  counters are reported as `unknown` (no fabricated zeroes). IPv4 TCP ports
  other than 80/443 are `tcp_other=direct/uninspected`; IPv4 protocols other
  than TCP/UDP are `ipv4_other=unknown/unknown` because no supported
  inspection path is exposed for them.
- Native WireGuard opt-in (`gateway start --transport wireguard`): IPv4 TCP/80
  and TCP/443 enter capture; UDP/53 to the WireGuard server tunnel address is
  relayed to the configured upstream DNS server (`dns=relay/uninspected`); all
  other UDP including QUIC/UDP/443, IPv4 TCP ports other than 80/443, and IPv4
  protocols other than TCP/UDP are fail-closed dropped and counted
  (`tcp_other=blocked/uninspected`, `udp=blocked/uninspected`,
  `quic=blocked/uninspected`, `ipv4_other=blocked/uninspected`); IPv6 is
  blocked and counted. No direct UDP NAT, QUIC decryption, or DNS
  decryption/inspection is claimed. `--block-quic` is an unsupported toggle
  for WireGuard and is rejected rather than reported as direct. See
  `docs/status/2026-12-26-min20-gateway-policy.md`.
- `confidence=inferred`: static per-device routing is association evidence, not
  a per-connection authenticated device identity.
- `device_id` is NULL until a stable device registry exists.
- `connection_id` is proxy-side diagnostic only. Exact TUN ingress connection
  correlation and multiple devices behind one source IP/NAT are deferred with
  accepted limits in ADR-0013; static metadata stays `inferred`, and no
  timing/domain/port similarity is used for association.

## Recovery and limits

- Supervisor records exit code/signal/reason and restores network state.
- Startup mutex and log rotation are implemented.
- launchd manages explicit service lifecycle only; recorded lifecycle and
  service-mode tests cover sleep/wake and Wi-Fi stale detection, but automatic
  network reconfiguration on Wi-Fi/IP change and multi-device-at-scale remain
  unsupported gates. See `docs/status.md` and `docs/release-checklist.md`.

## Release acceptance status (MIN-24 / GW-R9)

The current acceptance matrix is [Gateway Release acceptance matrix](gateway-release-acceptance-matrix.md);
its machine-readable form and sanitized evidence are in
`docs/status/evidence/min24/` with `MANIFEST.sha256`.

- **Automated/local evidence on current main (2026-12-27 closure rerun, not a
  Release):** crates/engine unit and integration tests, gateway runtime/compat/
  lease contracts, minimal tests, release build, Gateway CLI compat smoke (58
  PASS), MIN-49 CLI smoke (27 PASS), Lite runtime smoke (27 PASS on isolated
  rerun), `rc-smoke` (PASS=25 FAIL=0), package/archive/license/SBOM/no-sing-box
  checks, release-asset/manifest tests and UI gates pass locally. These are
  automated/local evidence, not whole-device acceptance.
- **Physical-device acceptance remains uncovered/UNEXECUTED:** no authorized
  iPhone, Android phone or standard desktop WireGuard client was available; the
  full R9-D matrix remains recorded as BLOCKED/UNEXECUTED in
  `docs/status/evidence/min24/physical-matrix.json`. No physical Gateway claim
  is made; the prior Mi 10 record is explicit proxy only, and hosted VM/
  loopback results are not physical evidence. Under the owner's open-source
  community scope (ADR-0020), MIN-24 physical acceptance is recommended to be
  marked Canceled/non-blocking for the community Preview, with evidence
  retained and any future GA claim requiring the physical matrix.
- **MIN-26 decision made:** Gateway remains Beta; WireGuard remains RC opt-in;
  default `gateway start` remains SingBox Beta compatibility; explicit
  `--transport singbox` is the fallback/rollback; no GA/default switch/Release
  is claimed. No open parent requires a future GA migration.
- **MIN-23 open-source closure:** Apple Developer ID/notarization/stapling/
  Gatekeeper are no longer blockers; the release workflow builds **unsigned
  community** artifacts with truthful unsigned status reports (no Apple
  credentials/secrets). Existing published assets remain unsigned/unnotarized
  history. Qualification/legal review of the six license-text `UNKNOWN` crates
  is still not claimed; see ADR-0020 and the closure report.

## Legacy PF warning

The old `proxybot start --gateway` / `proxybot gateway install|uninstall`
pf `rdr` path is **legacy and unsupported**. It is not the current gateway; do
not use it for new testing. It remains only for cleanup/diagnostics.

## Licensing, signing and distribution

ProxyBot is MIT; sing-box is GPL-3.0, supplied separately and not bundled or
modified in the beta. Release archives are checksum-verified and include
`THIRD_PARTY.md`, `THIRD_PARTY_INVENTORY.json`, `THIRD_PARTY_SBOM.cdx.json` and
`THIRD_PARTY_LICENSES.md` (collected upstream texts; 6 package-text gaps are
marked `UNKNOWN`); the release manifest maps source tag/commit, artifact
checksums, license hashes and unsigned-community status reports.

Under the owner's open-source community decision (ADR-0020, 2026-12-27) the
App Store is not used and Apple Developer ID signing, notarization, stapling and
Gatekeeper verification are **no longer release blockers or claimed**. Published
2.0.0/2.1.1/2.2.0/2.3.0 macOS assets and the unsigned community release workflow are
explicitly **unsigned / not Developer ID signed / not notarized**; the release
workflow performs no Apple signing or ad-hoc signing step. On arm64 macOS the
Rust linker may embed an ad-hoc linker signature (`adhoc,linker-signed`), which
is not Apple signing, not notarization and not a Gatekeeper acceptance. A raw
CLI tarball has no staplable bundle; Gatekeeper may warn/block depending on
download path/quarantine/host policy, and no clean-external-Mac Gatekeeper
acceptance is claimed. See ADR-0020, `docs/legal/sing-box.md`,
`docs/legal/gateway-dependency-audit.md` and `docs/gateway-release-notes.md`
(engineering boundary, not legal advice).
