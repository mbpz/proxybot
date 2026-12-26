# Gateway (Beta)

Gateway routes a test device's TCP traffic through macOS TUN + sing-box into
ProxyBot. It is **Beta**, not the Core supported mode. Explicit HTTP proxy
remains the default and safest workflow.

## Prerequisites

- macOS with root access for TUN/pf.
- ProxyBot running on `127.0.0.1:8088` (start it as the normal user first).
- A user-supplied **sing-box v1.14.4-compatible** binary built with
  `-tags with_gvisor`; ProxyBot does not bundle, redistribute or modify it. The
  operator is responsible for its GPL compliance. Exact version/revision/build
  tags are documented as a validation baseline, not enforced at runtime (startup
  checks the path and runs `sing-box check`).
- Test device on the same LAN, CA installed/trusted for HTTPS.

## Start

```bash
# terminal 1 (normal user)
proxybot start

# terminal 2 (root)
sudo proxybot gateway start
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

## Legacy PF warning

The old `proxybot start --gateway` / `proxybot gateway install|uninstall`
pf `rdr` path is **legacy and unsupported**. It is not the current gateway; do
not use it for new testing. It remains only for cleanup/diagnostics.

## Licensing, signing and distribution

ProxyBot is MIT; sing-box is GPL-3.0, supplied separately and not bundled or
modified in the beta. Release archives are checksum-verified only; published
2.0.0 and 2.1.1 macOS assets are unsigned and not notarized. See
`docs/legal/sing-box.md` and ADR-0014 for current facts, Gatekeeper limits and
the gates required before bundling, modifying or commercial/external
distribution (engineering boundary, not legal advice).
