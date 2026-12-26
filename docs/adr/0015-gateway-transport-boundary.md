# ADR-0015: GatewayTransport boundary and dual-backend contract

- **Status:** Proposed
- **Date:** 2026-12-26
- **Phase:** Gateway Release R1 (MIN-16)
- **Related:** MIN-15 Gateway Release technical plan, MIN-17 (native
  WireGuard data plane), MIN-26 (GA default decision), ADR-0010, ADR-0011

## Context

Gateway Beta is a macOS-only sing-box + TUN + pf supervisor. The Gateway
Release plan makes Rust native WireGuard the intended default while keeping
the current sing-box/TUN path as an explicit compatibility backend. Adding
WireGuard branches directly to `gateway_run.rs` would couple the supervisor,
state machine, UI and future storage to two unrelated transport
implementations and risk changing current root/pf/PID ownership behavior.

MIN-16 is only the boundary. A real WireGuard data plane, key lifecycle and
default switch are separate gated work; the default CLI must remain the
existing sing-box/TUN path until MIN-26 decides otherwise.

## Decision

1. `minimal/src/gateway_transport.rs` owns the transport-neutral contract:
   `GatewayTransport` (`preflight`, `start`, `stop`, `status`, `snapshot`),
   `TransportId`, `Capability`/`TransportCapabilities`, `PeerContext`,
   `TrafficPolicy`, `GatewayHealth`, `GatewayStatus`, `GatewaySnapshot`,
   `TransportEvent`, and `PreflightReport`.
2. `PeerContext` has explicit identity semantics. Existing TUN peers are only
   `InferredSourceIp` (or `Unknown`); `transport_peer_id`/`tunnel_addr` are
   reserved for future WireGuard public-key/tunnel-address
   `TransportConfirmed` peers. Sing-box metadata never claims
   `TransportConfirmed`.
3. `SingBoxTransport` is the explicit adapter for the existing
   `singbox_config`, `gateway_run` and `launchd` path. The CLI gateway
   start/stop/status/service commands call this adapter. The legacy
   `supervise`/`service` entry points remain internal sing-box-specific
   supervisor plumbing; new features must use `GatewayTransport`, not add
   transport switches to `gateway_run.rs`.
4. The existing `state.json` remains compatible. The only added field,
   `block_quic`, is optional (`#[serde(default)]`); old binaries ignore it and
   old state files read as `false`. PID ownership, root checks, failure
   recovery and legacy `gateway status` text are unchanged. Typed
   `snapshot`/`status` contain no sing-box config, TUN or pf types; backend
   launch options live in `SingBoxOptions`.
5. Only one backend may be active for a Gateway instance. An implementation
   must enforce this in preflight/start; `WireGuardTransportStub` currently
   always reports not ready, fails start/stop with "not implemented", and is
   neither CLI-selectable nor the default. Its capability set is a target
   contract declaration only, not a claim of working WireGuard support.
6. `LEGACY_DEFAULT_TRANSPORT` is `TransportId::SingBox`. No CLI default or
   release claim changes in GW-R1. MIN-26 owns any WireGuard default switch;
   GW-R1 does not add a user-facing transport flag.

## Consequences

- New transport work (GW-R2 and later) can be developed behind the typed
  contract and tested with in-memory fakes without root, TUN, pf or a real
  WireGuard socket.
- The current sing-box path remains the sole production implementation and
  keeps its Beta/root/external-binary limitations.
- `gateway_run.rs` still contains the legacy sing-box supervisor and recovery
  state machine in this change; moving or splitting those internals is a
  follow-up, not a GW-R1 requirement.
- UI/storage may consume `GatewaySnapshot`/`GatewayStatus`/`PeerContext`
  without sing-box-specific types, but R1 does not migrate every existing
  status/UI field.
- Real root/hosted regressions are not executed in this branch. The existing
  `.github/workflows/gateway-root-validation.yml` and
  `.github/scripts/gateway-root-validation.sh` remain the manual hosted
  verification path after review/merge.

## Evidence

- `minimal/src/gateway_transport.rs` unit tests: fake lifecycle, capability
  preflight, errors, snapshot, and WireGuard stub unavailable/not default.
- `minimal/src/gateway_run.rs` tests: existing stop/recovery/ownership suites
  plus typed snapshot and legacy `state.json` default-policy compatibility.
- Commands: `cargo test --locked --manifest-path minimal/Cargo.toml`,
  `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`,
  and `rustfmt --edition 2021 --check minimal/src/gateway_transport.rs`.
