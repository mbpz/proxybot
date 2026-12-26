# MIN-20 (GW-R5) DNS/UDP/QUIC transport policy and non-HTTP observability

Date: 2026-12-26
Branch: `claude/gateway-r5-policy`
Status: implemented locally; full tests/clippy run locally. No root, TUN/pf,
launchd, real-device, or physical-Mac validation was run for this change.

## Scope

GW-R5 makes the existing WireGuard DNS relay and fail-closed drops explicit as
a transport-neutral policy plus observable counters/timestamps. It does **not**
implement direct UDP NAT, QUIC interception, or DNS decryption/inspection.

## Explicit effective policy

`minimal/src/gateway_transport.rs` exposes `TransportTrafficPolicy` on every
`GatewaySnapshot.traffic.policy` / status JSON. Each class carries a
`TrafficHandling` (`captured`, `direct`, `relay`, `blocked`, `unsupported`,
`unknown`) and `TrafficInspection` (`inspected`, `uninspected`, `unknown`).

| Class | `SingBoxTransport` | `WireGuardTransport` (GW-R5) |
|---|---|---|
| HTTP/80 | `captured/inspected` | `captured/inspected` |
| HTTPS/443 | `captured/inspected` | `captured/inspected` |
| DNS | `direct/uninspected` | `relay/uninspected` (UDP/53 to server tunnel address -> configured upstream) |
| Other UDP | `direct/uninspected` | `blocked/uninspected` |
| QUIC (UDP/443) | `direct/uninspected`; `blocked/uninspected` with `--block-quic` | `blocked/uninspected` always (no direct QUIC path) |
| IPv6 | `unsupported/uninspected` | `blocked/uninspected` |

Notes:

- WireGuard default policy is fail-closed: only IPv4 TCP/80, TCP/443 and
  UDP/53 to the server tunnel address are accepted; every other IPv4 UDP packet
  (including QUIC/UDP/443), IPv6 payload, and other protocol/port is dropped and
  counted. No direct UDP NAT path exists or is claimed.
- `--block-quic` is not a supported WireGuard toggle. `WireGuardTransport`
  rejects `block_quic=true` in preflight instead of pretending QUIC is direct
  or that the toggle changed anything; the effective policy always reports
  `blocked/uninspected`. SingBox reports `blocked/uninspected` for QUIC when
  `--block-quic` is enabled.
- HTTP/HTTPS `captured` means the existing local TLS/transparent capture path
  receives the stream; it is not a promise that pinned apps trust the CA.
- DNS and QUIC remain `uninspected` for both transports. No DNS query logging,
  DNS decryption, or QUIC/HTTP3 decryption is added.

## Counters and freshness

`minimal/src/gateway_transport.rs` exposes `TrafficObservability`:

```text
traffic: {
  policy: { http, https, dns, udp, quic, ipv6 },
  counters: TrafficCounters,
  counters_status: "live" | "stale" | "unknown" | "unavailable",
  updated_at_ms: <unix ms or null>
}
```

- Every counter is `Option<u64>` in JSON: `null` means unknown/unavailable and
  is never fabricated as `0`.
- **SingBoxTransport** cannot obtain truthful per-class counters from the
  external sing-box process. It reports the effective policy, all counters
  `null`, `counters_status=unknown`, and `updated_at_ms=null`. The CLI status
  line prints `unknown` for each count.
- **WireGuardTransport** reports live native runtime counters:
  - `http_captured` / `https_captured`: TCP handoffs accepted by the capture
    path on port 80 / 443 (connection handoffs, not HTTP request counts).
  - `dns_queries`: UDP/53 queries observed on the tunnel DNS socket.
  - `dns_relayed`: queries whose genuine upstream response was returned to the
    client with the original txid restored.
  - `dns_direct`: always `0` for WireGuard (DNS is relayed, not direct).
  - `dns_failures`: invalid/expired/queue-full/upstream-send/receive errors and
    wrong-txid responses. It can count more than one error for a query.
  - `udp_direct` / `quic_direct`: always `0` (no direct UDP/QUIC path).
  - `udp_blocked`: non-DNS UDP packets dropped by fail-closed policy, including
    QUIC and IPv6 UDP.
  - `quic_blocked`: UDP/443 packets dropped (a subset of `udp_blocked`,
    covering IPv4 and directly-parsed IPv6 UDP/443).
  - `ipv6_dropped`: IPv6 payloads dropped (overlaps `udp_blocked` /
    `quic_blocked` when IPv6 carries UDP/443).
  - `other_dropped`: IPv4 non-TCP/UDP protocols, TCP ports other than 80/443,
    and packet-drain failures outside those classes.
  - `rejected_packets`: WireGuard datagrams rejected before/at decapsulation
    (unknown peer, bad handshake/decryption, source outside AllowedIPs).
  - `unsupported_protocol_dropped` remains as the legacy IPv4 unsupported
    total (UDP/other drops; IPv6 is counted separately in `ipv6_dropped`).
- `updated_at_ms` for WireGuard is the last runtime counter publication time
  (`traffic_updated_at_ms`); `counters_status=live` only while the runtime
  health is `running`.
- `gateway status` prints `policy ...` and `traffic ...` lines for both
  backends. WireGuard daemon state (`<data-dir>/wireguard-daemon/state.json`)
  contains `policy`, typed `traffic`, and the legacy flat counters for
  compatibility.

## Restart, policy changes, and legacy state

- Each WireGuard runtime instance starts with fresh zero counters and a new
  `traffic_updated_at_ms`; stopping/restarting does not inherit previous
  counters or stale policy. `WireGuardRuntimeConfig` carries the requested
  `TrafficPolicy`, and the effective fail-closed policy remains
  `blocked/uninspected` even if a runtime is configured directly with
  `block_quic=true`.
- SingBox snapshots derive effective policy fresh from persisted
  `state.block_quic`; changing the flag changes `quic` between `direct` and
  `blocked` (never `direct` while `block_quic` is true) and counters remain
  unknown rather than carrying invented values.
- Legacy WireGuard daemon JSON without `policy`/`traffic` deserializes with
  unknown policy, all-null counters, `status=unknown`, and no timestamp; it is
  never shown as zero or direct.
- A WireGuard daemon restart writes fresh state from the new runtime; a stale
  old state record is removed before a new daemon starts.

## Tests added/updated

- `wireguard_runtime::tests::minimal_dns_udp53_relay_works_through_tunnel`:
  real UDP/53 relay through boringtun/smoltcp, `dns_relayed=1`, policy
  `dns=relay/uninspected`.
- `slow_dns_upstream_does_not_block_tcp_or_loop`: slow valid upstream response
  still relays and counts without blocking TCP.
- `dns_rejects_wrong_source_and_wrong_txid`: wrong-source/wrong-txid responses
  do not relay; genuine response relays once and rejection increments failures.
- `unsupported_udp_quic_and_ipv6_are_dropped_and_counted`: IPv4 QUIC/UDP/443 and
  IPv6 UDP/443 are dropped and counted in `udp_blocked`, `quic_blocked`,
  `ipv6_dropped`; neither direct counter moves.
- `real_handshake_and_tcp_loop_reach_typed_handoff` and
  `http_and_https_handoffs_have_separate_captured_counters`: HTTP/80 and
  HTTPS/443 handoffs count separately and report captured/inspected policy.
- `restart_does_not_inherit_counters_or_policy_state`: rejected packet count
  resets on restart; a new runtime with requested `block_quic=true` still
  reports QUIC blocked/uninspected and fresh counters/timestamp.
- `gateway_transport` tests for SingBox policy `direct` vs `blocked` and
  all-null/unknown counters, WireGuard explicit fail-closed policy, and no
  fabricated default observability.
- `gateway_run::tests::typed_snapshot_maps_state_and_legacy_state_defaults_policy`
  covers SingBox policy changes and unknown counters.
- `wireguard_daemon` tests cover explicit blocked policy/status lines, JSON
  round-trip, legacy state defaulting to unknown, and mapping runtime counters +
  timestamp into daemon state.

## Verification

- `cargo test --offline --locked --manifest-path minimal/Cargo.toml`
- `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`
- `rustfmt --edition 2021 --check` on modified Rust modules (excluding root
  `main.rs` full-module reformat).

## Residual limits and non-claims

- No direct UDP NAT, QUIC interception/decryption, DNS decryption/inspection,
  DNS-over-HTTPS/DoT policy, or exhaustive DNS leak prevention claim. DNS is
  only relayed for UDP/53 addressed to the server tunnel address to the
  configured upstream; other DNS transports/ports are blocked/counted as UDP
  or IPv6.
- Counter granularity is connections/packets/queries, not bytes, flows, or
  per-domain breakdown; overlapping dimensions (`udp_blocked`/`quic_blocked`/
  `ipv6_dropped` and legacy `unsupported_protocol_dropped`) are documented
  rather than mutually exclusive.
- WireGuard daemon state is written periodically (up to ~250 ms lag) from
  sanitized runtime status; `gateway status` flags stale/unowned state.
- SingBox counters are unknown because the external binary does not expose
  reliable per-class counters; policy describes ProxyBot's generated config and
  can be changed by an operator modifying the external sing-box config.
- WireGuard→authenticated capture handoff integration remains joint work after
  R2/R4 merge; GW-R5 policy/counters do not change that identity boundary.
- Real root/launchd/pf/TUN/device validation and full DNS leak testing are not
  performed by these unit/integration tests.
