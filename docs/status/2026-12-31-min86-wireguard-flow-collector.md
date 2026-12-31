# MIN-86 WP2 — native WireGuard flow collector slice

- **Date:** 2026-12-31
- **Issue:** MIN-86 / FULLTEST-T15
- **Baseline:** `main@80426e7`
- **Branch:** `feat/min86-wireguard-flow-collector`
- **Scope:** native WireGuard runtime and daemon status only; no release build,
  packaging, Xiaomi 9 device, root/pf/TUN or external sing-box work.

## Result

The native WireGuard worker now collects payload-free L3/L4 evidence from the
tunnel packets it actually decrypts and the responses smoltcp emits for
encapsulation. This advances WP2 beyond the schema-only slice; it does not
implement WP3–WP7 or close MIN-86.

The collector is a bounded 256-record `FlowEvidenceBuffer`. Repeated matching
observations aggregate packet and byte counts. L3 packet/byte totals are
cumulative for the runtime instance; `l4_flows` is the number of L4 records
still retained by the bounded table. Direction and outcome are part of the
record key, so this is a retained unidirectional/outcome record count: one
request/response exchange may contribute multiple records and the value is
neither a canonical bidirectional-flow count nor a lifetime open-flow total.
Every packet also records timestamps, direction, backend, verified WireGuard
peer identity and confidence. No packet payload, header bytes, certificate,
credential or secret is stored in the snapshot.

Routing outcome remains truthful:

- an observed policy drop records `dropped`;
- accepted device-to-remote ingress records `unknown` because entering
  smoltcp or a handoff does not yet prove an eventual forwarded response;
- a response is `relayed` only after encapsulation and every resulting UDP
  datagram was sent in full to an endpoint; encapsulation failure, missing
  endpoint, partial send or send error records `dropped`;
- route configuration, HTTP handoff counters and TLS/HTTP application records
  remain separate from this L3/L4 evidence.

IPv4 TCP/UDP packets record as L4 only when the declared IP length agrees with
the available packet and the complete unfragmented transport header is sound:
TCP includes a valid data offset of at least 20 bytes, and UDP includes a
length of at least 8 bytes contained in the IP payload. IPv4 fragments retain
the protocol and endpoints without invented ports. IPv6 validates its payload
length and walks common unencrypted extension headers; TCP/UDP use the same
complete-header checks, and any fragment withholds ports. Truncated,
length-inconsistent or otherwise unsupported packets remain honest L3/unknown
observations rather than fabricated flows.

The in-memory snapshot with bounded per-flow records is published on
`WireGuardRuntimeStatus.flow_evidence`. `DaemonState.flow_evidence` persists
only aggregate counters, freshness and timestamp with `records` deliberately
empty: the daemon writes state about every 250 ms, so endpoint/peer flow
metadata must not become a disk log. It is `live` while the collector is
active and `stale` after clean runtime stop. Older daemon JSON without the
field defaults to the unavailable snapshot. The field is not yet projected
through `GatewayUiStatus` or SQLite; the external sing-box collector remains
absent.

## Changed source

- `crates/proxybot-core/src/flow.rs`: documents the native owner and exposes
  bounded mutable iteration for same-flow aggregation.
- `crates/proxybot-engine/src/gateway/wireguard_runtime.rs`: packet-tuple
  parser, bounded collector, bidirectional runtime hooks and snapshot publish.
- `crates/proxybot-engine/src/gateway/wireguard_daemon.rs`: serialized
  aggregate-only `flow_evidence` with legacy default and runtime propagation;
  per-flow records are stripped before disk persistence.
- `minimal/src/wireguard_daemon.rs`, `minimal/src/core_parity_tests.rs` and
  engine UI test fixtures: update explicit status constructors; no Lite UI or
  transport policy changed.
- `docs/adr/0022-full-device-traffic-coverage-and-capture-layers.md`: records
  exactly what this WP2 slice now proves and what remains pending.

## Verification

All commands are lightweight debug/unit tests under the repository CI-only
packaging policy.

- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-core flow::tests`
  — 6 unit tests pass.
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::wireguard_runtime::tests::wireguard_flow`
  — parser, extension/fragment boundaries, aggregation, eviction and
  payload-free serialization pass.
- The complete non-ignored native runtime module passes **19/19** tests; its
  five release/manual concurrency and soak tests remain explicitly ignored by
  their existing annotations.
- The real handshake/TCP loop proves an accepted IPv4 TCP flow is observed in
  `device_to_remote/unknown` with the peer public key, and encapsulated
  responses are observed in `remote_to_device/relayed`.
- The blocked UDP/QUIC/IPv6 test proves two real packets (IPv4 and IPv6) become
  two L4/dropped records with confirmed peer identity and no `quic-payload` in
  serialized evidence.
- Parser negative cases keep truncated or inconsistent IPv4/IPv6 lengths and
  incomplete TCP/UDP headers at L3/unknown. An illegal RFC 4302 AH `len=0`
  header followed by a plausible TCP header also stays L3/unknown. The UDP
  helper rejects partial and failed sends, so `relayed` requires a complete
  datagram write.
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::wireguard_daemon::tests::daemon_state`
  — runtime propagation, JSON round-trip and legacy missing-field default
  pass.
- `cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib gateway::ui::tests`
  — 4 existing WireGuard policy/view tests remain green.
- `cargo test --locked --manifest-path minimal/Cargo.toml gateway_transport_policies_counters_and_snapshot_match_lite`
  — Lite/engine compatibility remains green.
- `cargo clippy --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib --no-deps -- -D warnings`
  — passes for the changed engine crate. A broader clippy invocation including
  all core tests still stops on the pre-existing `QueryResponse`
  `large_enum_variant` warning in `proxybot-core/src/contract.rs`; this change
  does not modify that contract.

## Remaining MIN-86 work

This slice proves that native WireGuard can observe packets that reach its
decrypt/encrypt loop. It does not route IPv4 other TCP ports, other UDP,
non-TCP protocols or IPv6; those remain WP3–WP5. The external sing-box path
still has no trustworthy collector. UI projection, durable retention/query,
fake-backend product integration and a CI-artifact Xiaomi 9 matrix remain
open. Root/TUN/pf and physical-device evidence were not run in this worker.
