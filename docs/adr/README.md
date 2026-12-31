# Architecture Decision Records

Architecture Decision Records (ADRs) capture decisions that are binding for
ProxyBot: choices that affect a public interface, a persistence model, a
security boundary, the release contract, or the product tiers. They are
deliberately short; the current code and tests remain the authority on behavior.
Older ADRs describe the former Tauri app where ADR-0012 supersedes them.

## Index

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-single-composition-root-and-layering.md) | Single composition root and layered adapters | Accepted |
| [0002](0002-explicit-proxy-first.md) | Explicit proxy is the Core capture mode | Accepted |
| [0003](0003-capture-event-and-persistence-ownership.md) | Capture Event and SQLite persistence ownership | Accepted |
| [0004](0004-generated-desktop-contract.md) | Generated Desktop Contract as the IPC seam | Accepted (migration in progress) |
| [0005](0005-product-tiers.md) | Product tiers: Core, Advanced, Labs | Accepted |
| [0006](0006-single-product-version-and-release-contract.md) | Single Product Version and signed release contract | Accepted |
| [0007](0007-lightweight-positioning.md) | Lightweight positioning and removal of Android SSL bypass | Accepted |
| [0008](0008-rockxy-clean-room-parity.md) | Rockxy Community clean-room parity policy | Accepted |
| [0009](0009-gateway-device-identity.md) | Gateway device identity and metadata | Accepted |
| [0010](0010-gateway-beta-boundary.md) | Gateway beta boundary and lifecycle | Accepted |
| [0011](0011-launchd-gateway-boundary.md) | launchd boundary for Gateway | Proposed |
| [0012](0012-minimal-multiplatform-release.md) | Minimal CLI and Windows x64 release | Accepted |
| [0013](0013-gateway-ingress-connection-identity.md) | Gateway ingress connection identity and adapter decision | Accepted (adapter deferred) |
| [0014](0014-distribution-licensing-and-macos-signing.md) | Distribution licensing boundary and macOS signing | Accepted (engineering boundary; signing-gate portion superseded by ADR-0020; not legal advice) |
| [0015](0015-gateway-transport-boundary.md) | GatewayTransport boundary and dual-backend contract | Proposed |
| [0016](0016-wireguard-transport-data-plane.md) | Rust-native WireGuard transport data plane (GW-R2) | Proposed |
| [0017](0017-gateway-device-registry.md) | Gateway device registry and confirmed/inferred identities | Proposed |
| [0018](0018-wireguard-authenticated-handoff-bridge.md) | Authenticated WireGuard handoff bridge into capture | Proposed |
| [0019](0019-rune-native-ui-feasibility.md) | Native desktop UI feasibility: Rune shell (PB2-D0/D3 / MIN-32+43+47+34) | Proposed (conditional-go for D1; D3 real-engine shell pending review) |
| [0020](0020-open-source-community-and-gateway-beta.md) | Open-source community distribution, unsigned macOS artifacts, Gateway Beta/RC | Accepted (owner decision; implementation merged at `d025336`) |
| [0021](0021-wifi-only-gateway-and-ca-onboarding.md) | Wi-Fi-only transparent gateway, WireGuard advanced opt-in, public CA onboarding | Proposed (MIN-64 decision for MIN-63; MIN-65 backend, MIN-66/67 UI) |
| [0022](0022-full-device-traffic-coverage-and-capture-layers.md) | Full-device traffic coverage, capture layers, and convergence | Accepted (owner option M1, 2026-12-31; WP0 resolved; WP2 schema slice only, no collector) |

## When to write an ADR

Write one when a change:

- alters a public interface or the desktop IPC contract;
- changes the persistence model or the owner of persisted facts;
- changes a security boundary (certificates, listeners, privileges, CSP,
  capabilities, secrets);
- changes the release or version contract;
- moves a capability between Core, Advanced, and Labs;
- records a decision the project is likely to revisit.

Bug fixes, refactors that preserve behavior, and routine dependency updates do
not need an ADR.

## Format

Every ADR uses the same sections:

- **Status** — `Proposed`, `Accepted`, `Deprecated`, `Superseded`, or `Rejected`.
- **Context** — the forces and constraints that made a decision necessary.
- **Decision** — what is now binding, in imperative language.
- **Consequences** — what becomes easier, what becomes harder, and what remains
  open.
- **Evidence** — repository paths or commands that verify the decision.

To add an ADR, copy the shape of an existing record, use the next number, and
link it from the index above. To change a decision, write a new ADR that
supersedes the old one instead of rewriting history.
