# Gateway (Beta)

Gateway is the macOS Beta feature that routes a test device's TCP traffic into
ProxyBot. It has two explicitly selected backends, and it is **Beta**, not the
Core supported mode. Explicit HTTP proxy remains the default and safest
workflow.

| Backend | Label | How to select | Requirements |
| --- | --- | --- | --- |
| Rust-native WireGuard | **Release Candidate, opt-in** | `proxybot gateway start --transport wireguard` (explicit only) | None of root/TUN/pf/launchd/external binary |
| TUN + sing-box | **Beta compatibility** | `proxybot gateway start --transport singbox` or the unchanged default `proxybot gateway start` (MIN-26 decision: Beta/RC stays, no default switch) | macOS root, TUN/pf, launchd optional, separately installed sing-box |

The default `gateway start` backend remains **SingBox Beta compatibility**.
The MIN-26 decision (ADR-0020, 2026-12-27) closes the default-switch/GA
question as **keep Gateway Beta, keep WireGuard Release Candidate opt-in, keep
the legacy SingBox Beta compatibility default and explicit fallback**; no GA
tag, stable Gateway Release or default switch is made. Do not describe the
default Release as free of root/TUN/pf/sing-box; only the explicit WireGuard
Release Candidate opt-in path drops those prerequisites. The two backends share
one engine-owned host-wide lease and can never run in parallel for one Gateway
instance. See [compatibility, migration and rollback](gateway-compatibility-migration.md).

## SingBox Beta compatibility prerequisites and start

- macOS with root access for TUN/pf.
- ProxyBot running on `127.0.0.1:8088` (start it as the normal user first).
- A user-supplied **sing-box v1.14.4-compatible** binary built with
  `-tags with_gvisor`; ProxyBot does not bundle, redistribute or modify it. The
  operator is responsible for its GPL compliance. Exact version/revision/build
  tags are documented as a validation baseline, not enforced at runtime (startup
  checks the path and runs `sing-box check`).
- Test device on the same LAN, CA installed/trusted for HTTPS.

```bash
# terminal 1 (normal user)
proxybot start

# terminal 2 (root)
sudo proxybot gateway start --transport singbox
# the unchanged default also selects the same Beta compatibility backend:
# sudo proxybot gateway start
# or with QUIC fallback policy:
sudo proxybot gateway start --block-quic
# or with per-device identity routing:
sudo proxybot gateway start --devices minimal/examples/devices.json
```

On the device set the Wi-Fi **gateway** to the Mac's LAN IP. HTTP proxy OFF,
DNS can stay on the router.

`gateway start` waits for a real `running` state, writes
`/tmp/proxybot-gateway/state.json`, and logs under
`/tmp/proxybot-gateway/instances/<instance>/`.

## WireGuard Release Candidate opt-in start (community unsigned build)

```bash
proxybot start                       # terminal 1, normal user
proxybot gateway peer add "Phone" --qr terminal --state <wg-state.json>
proxybot gateway start --transport wireguard --wg-state <wg-state.json>
proxybot gateway status
proxybot gateway stop
```

On the device import the one-time WireGuard config/QR. This path does not
require root, TUN/pf, launchd or sing-box; its policy is fail-closed (IPv4
TCP/80 and TCP/443 captured, UDP/53 relayed to the configured upstream, other
UDP including QUIC blocked/uninspected, IPv6 blocked). The default `gateway
start` is not switched to WireGuard; the MIN-26 decision (ADR-0020) keeps it
as Beta/RC opt-in, with explicit `--transport singbox` fallback/rollback.
Use `<data-dir>/wireguard/peers.json` consistently for peer state and
`--wg-state` if you override it; stopping the Gateway restores device
networking and releases the backend lease. If a WireGuard start fails, run
`proxybot gateway stop`, check `proxybot gateway status` / `gateway doctor`,
and fall back to explicit HTTP proxy or explicit SingBox Beta compatibility.
Published `minimal-v2.1.1` assets predate this Rust WireGuard Gateway code;
source version **2.2.0** is prepared for the upcoming unsigned community
`minimal-v2.2.0` release and includes Gateway RC. Until the supervisor/CI
publishes it, use a current source/local unsigned community build (see release
notes).

## Compatibility doctor

```bash
proxybot gateway doctor
proxybot gateway doctor --transport wireguard --wg-state <FILE>
proxybot gateway doctor --transport singbox --singbox <PATH>
```

The engine produces a typed, non-printing report (the CLI only renders it):
effective backend and maturity, lease occupancy and legacy state, root/TUN/pf,
external sing-box availability (stat only, never executed), version/build-tag
`UNKNOWN` hints, WireGuard RC prerequisites, policy toggle consistency and
migration/rollback hints. `UNKNOWN` is never shown as success; the doctor
does not start/stop a backend or create TUN/pf state and never prints secrets
or executes user paths.

## Status and stop

```bash
proxybot gateway status
sudo proxybot gateway stop
```

The local Web UI (`proxybot start`, then open the printed URL) has a
**Gateway** tab showing current transport (WireGuard / SingBox Beta), health,
listening endpoint, peer handshake/RX/TX/errors, typed traffic policy, real
counters/freshness, and a timestamped health timeline. The same tab includes
the Device registry with WireGuard-confirmed vs TUN-inferred/unknown identity
labels and rename/revoke/delete management. The UI is read-only for gateway
processes and never generates or displays one-time WireGuard private keys;
peer add/QR/start/status/stop remain CLI guidance in Setup. No physical-device
validation is claimed by the UI.

`stop` signals the supervisor and restores pf/forwarding. Repeated stop is
idempotent. If the supervisor was killed, stop recovers stale state and only
kills an orphan sing-box whose command still references this instance's config.

## Observability

- HTTPS requests: MITM, `client_ip` only when trusted metadata exists.
- HTTP/80: MITM, identity unknown.
- UDP/DNS (sing-box mode): direct and uninspected by default; not decrypted or
  represented as HTTP. `--block-quic` rejects UDP/443 at the sing-box route
  layer (reported as `quic=blocked/uninspected`, never direct) to test TCP
  fallback; it is not a promise that every app falls back. Sing-box per-class
  counters are reported as `unknown` (no fabricated zeroes).
- Native WireGuard opt-in (`gateway start --transport wireguard`): IPv4 TCP/80
  and TCP/443 enter capture; UDP/53 to the WireGuard server tunnel address is
  relayed to the configured upstream DNS server (`dns=relay/uninspected`); all
  other UDP including QUIC/UDP/443 is fail-closed dropped and counted
  (`udp=blocked/uninspected`, `quic=blocked/uninspected`); IPv6 is blocked and
  counted. No direct UDP NAT, QUIC decryption, or DNS decryption/inspection is
  claimed. `--block-quic` is an unsupported toggle for WireGuard and is
  rejected rather than reported as direct. See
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
2.0.0/2.1.1 and upcoming 2.2.0 macOS assets and the unsigned community release workflow are
explicitly **unsigned / not Developer ID signed / not notarized**; the release
workflow performs no Apple signing or ad-hoc signing step. On arm64 macOS the
Rust linker may embed an ad-hoc linker signature (`adhoc,linker-signed`), which
is not Apple signing, not notarization and not a Gatekeeper acceptance. A raw
CLI tarball has no staplable bundle; Gatekeeper may warn/block depending on
download path/quarantine/host policy, and no clean-external-Mac Gatekeeper
acceptance is claimed. See ADR-0020, `docs/legal/sing-box.md`,
`docs/legal/gateway-dependency-audit.md` and `docs/gateway-release-notes.md`
(engineering boundary, not legal advice).
