# MIN-22 (GW-R7) Gateway Web UI, health timeline, and onboarding guidance

Date: 2026-12-26
Branch: `claude/gateway-r7-ui`
Status: implemented locally; full Rust tests, clippy, and Node frontend
regression tests were run. No physical iPhone/Android device, real browser
automation, root/TUN/pf/launchd run, or physical-Mac validation was performed.

## Scope

The embedded local Web UI now has an explicit **Gateway** tab backed by a
read-only local API. It shows the current transport, health, listening
endpoint, peer handshake/RX/TX/error data, explicit effective traffic policy,
truthful counters/freshness, and a health timeline. A Device registry panel
supports viewing/renaming/revoking/deleting records. The Setup Gateway section
was reworked to lead with the Rust WireGuard path while retaining a clearly
labelled SingBox Beta compatibility section.

## Local API

Added `GET /api/gateway/status` (`minimal/src/web.rs` -> `minimal/src/gateway_ui.rs`):

- Returns a platform-neutral `GatewayUiStatus` JSON view:
  - `supported`, `available`, `source` (`wireguard_daemon`,
    `singbox_supervisor`, `none`, or `unsupported`), `transport`, `health`,
    `listen_endpoint`, `requested_policy.block_quic`;
  - typed effective `traffic.policy` (`http`, `https`, `dns`, `udp`, `quic`,
    `ipv6` with `handling`/`inspection`), truthful `traffic.counters` (each
    field nullable; `null` = unknown), `counters_status`, `updated_at_ms`;
  - `peers` with identity (`confirmed` / `inferred` / `unknown`), transport
    peer key, tunnel/source address, display name, last handshake, RX/TX bytes,
    last error, and an **online** flag;
  - `lifecycle` (instance id, supervisor/child pid, started, last heartbeat),
    `recovery` status/errors, `state_updated_at_ms`, `timeline`, `error`.
- On macOS, WireGuard status is read from the sanitized user-private daemon
  state (`<data-dir>/wireguard-daemon/state.json`) with canonical process
  ownership validation; stale/dead state is marked `health=stale`,
  `counters_status=stale`, and peers offline. SingBox status is derived from
  the existing supervisor state via `gateway_run::web_status()`; endpoint
  includes TUN/tunnel/LAN details. An active WireGuard daemon takes precedence;
  an active SingBox supervisor is preferred over stale WireGuard state.
- Peer `online` is a documented freshness heuristic: daemon/runtime is live,
  gateway health is `running`, and last handshake is within 180 seconds
  (`peer_online_window_ms`). It is not proof of an active traffic flow.
- On non-macOS hosts the endpoint returns `supported=false`,
  `source=unsupported`, no transport/traffic/peers; explicit HTTP proxy UI
  remains available.
- Health timeline entries are built only from real available timestamps:
  instance started, state updated, counters updated, peer handshakes, and an
  error entry when a state timestamp/error exists. Missing timestamps are
  omitted rather than fabricated.
- The API is read-only. Peer creation/QR remains in the CLI (`proxybot gateway
  peer add`), so one-time device private keys/configs never enter the web API,
  browser history, or logs.

## Gateway and Device registry UI

- New **Gateway** tab:
  - summary badges for transport (`WireGuard` / `SingBox (Beta compatibility)`),
    health, source, state freshness, and traffic freshness;
  - listening endpoint and lifecycle metadata;
  - effective policy grid showing `captured/inspected`,
    `direct/uninspected`, `relay/uninspected`, `blocked/uninspected`,
    `unsupported/uninspected`, or `unknown/unknown` exactly as reported;
  - counters grid showing `unknown` for null/unavailable values and explicit
    `counters_status` + update age (never fabricated zeroes);
  - peer cards with registry display name when matched by public key,
    `WireGuard confirmed` / `TUN inferred` / `identity unknown` badge, online
    heuristic label, last handshake time/age, RX/TX, and last error;
  - newest-first health timeline and recovery/error display;
  - explicit notes that DNS/QUIC are uninspected and no decryption or
    direct-UDP claim is made.
- **Device registry** panel (same Gateway tab):
  - lists registry records with transport, identity evidence
    (`identity_source` + `confidence`), public key or source IP, tunnel
    address, network/generation/instance, first/last seen, last session,
    session count, revoked timestamp, notes, and status badge;
  - clear identity labels: **WireGuard confirmed** (transport-confirmed public
    key), **TUN inferred** (source IP, generation-scoped), and **identity
    unknown** (unknown handshakes are not registered; unregistered count shown
    separately);
  - inline rename + notes form, revoke (confirmed; keeps history), and delete
    (confirmed; explicitly warns it unlinks historical request device links);
    calls existing `/api/registry/devices/{id}/rename|revoke|delete`;
  - periodic refresh is suppressed while a rename form is open so edits are not
    wiped.
- Request list/detail identity labels were updated to use the same
  `WireGuard confirmed` / `TUN inferred` / `identity unknown` wording.

## Setup Gateway rewrite

`minimal/web/index.html` Mode 2 now leads with **Rust WireGuard first
(macOS Beta)**:

1. Start capture (`proxybot start`).
2. Add peer (`proxybot gateway peer add "Phone" --qr terminal`) — explicitly
   documented as one-time terminal-only config/QR; manage with list/rename/revoke.
3. Start/status/stop (`proxybot gateway start --transport wireguard`,
   `proxybot gateway status`, `proxybot gateway stop`).
4. Configure device with WireGuard config/QR; DNS defaults to server tunnel
   address `10.7.0.1`, AllowedIPs IPv4-first `0.0.0.0/0`; policy states UDP/53
   relay only, other UDP/QUIC and IPv6 blocked/counted, no direct UDP NAT or
   DNS/QUIC decryption/inspection claim.

A nested **SingBox Beta compatibility mode** keeps the root/TUN/pf and
user-supplied sing-box (GPL, not bundled) instructions and notes its different
policy/counter semantics. Old unverified copy such as “verified on phone” was
removed; the page explicitly states that local automated tests are not a claim
of physical phone/browser validation. The LAN CA page Gateway text was updated
to point to WireGuard-first guidance as well.

## Responsive / accessibility

- Added narrow-screen (`max-width: 760px`) layout rules: header/nav wrap,
  toolbar inputs wrap, responsive panel padding, single-column key/value and
  metadata grids, full-width detail panel, horizontally scrollable existing
  tables, and centered QR.
- New controls use semantic buttons/labels/details, `type="button"`,
  `role="status"` / `aria-live="polite"` for Gateway summary and action
  notices, `aria-pressed` on tabs, and visible `:focus-visible` outlines.
- Cards/grids replace wide tables for Gateway peers/devices/counters/policy.

## Frontend helper + tests

- Added `minimal/web/gateway-ui.js` (served at `/gateway-ui.js`) with pure
  formatting helpers used by the UI and tested directly in Node:
  policy rows/classes, counter rows, unknown handling, freshness/age/timestamp,
  bytes, identity labels/classes, transport label, peer online text, timeline
  labels, and health classes.
- Extended `minimal/web/ui-regression.test.cjs`:
  - Gateway panel/device registry wiring and `/api/gateway/status`/registry
    action endpoints;
  - WireGuard-first Setup ordering and SingBox Beta compatibility presence;
    removal of unverified physical-device claims; non-decryption/non-direct-UDP
    wording;
  - confirmed vs inferred vs unknown identity and WireGuard fail-closed policy
    semantics (never `quic=direct`);
  - null counters -> `unknown`, live vs unknown freshness;
  - responsive/accessibility markers;
  - `node --check` syntax validation of inline dashboard JS and `gateway-ui.js`.

## Rust/API tests

- `gateway_ui` (macOS): WireGuard record -> typed policy/counters/peers/
  timeline with confirmed identity and 180s online heuristic; stale state ->
  stale health/counters and offline peers; SingBox snapshot -> blocked QUIC
  with `unknown`/all-null counters; empty/unsupported status has no transport.
- `web::tests::gateway_status_handler_returns_ui_contract`: handler returns
  supported/unsupported contract and serializable JSON fields.
- `web::tests::registry_api_lists_renames_revokes_and_deletes_devices`:
  handler-level registry list, rename (+ conflict), revoke, delete/missing,
  WireGuard confirmed vs TUN inferred records.

## Verification run locally

- `cargo test --offline --locked --manifest-path minimal/Cargo.toml`
- `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings`
- `node minimal/web/ui-regression.test.cjs`
- `node minimal/web/tls-hints.test.cjs`
- `node --test minimal/web/curl.test.mjs`

## Non-claims and residual limits

- No physical iPhone/Android WireGuard onboarding, QR scanning, browser
  automation, root/TUN/pf/launchd, or real-Mac validation was performed here.
- The Web UI does not generate WireGuard peer private keys/configs/QR and does
  not start/stop privileged processes; those remain CLI operations. One-time
  peer delivery stays stdout-only by design.
- Peer `online` is a handshake-recency heuristic while the daemon is live, not
  an active-flow or application-session assertion.
- Device registry rename/revoke/delete affect future capture attribution and
  historical links; delete is irreversible for registry links (existing API
  semantics). Revoke is preserved for audit attribution.
- SingBox live per-peer stats are unavailable and its counters remain unknown;
  policy reflects ProxyBot's generated config, not an external modified config.
- Registry has no unknown-handshake rows by design; unknown requests remain
  `identity unknown` without a `device_id`.
