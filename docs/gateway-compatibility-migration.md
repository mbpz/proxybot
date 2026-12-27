# Gateway backend compatibility, migration, downgrade and rollback

- **Status:** current boundary after MIN-29 / GW-R12 and the MIN-26 decision
  (ADR-0020, 2026-12-27).
- **MIN-26 decision — Beta/RC, not GA:** Gateway remains **Beta**; the default
  `gateway start` backend remains **SingBox Beta compatibility**; WireGuard is
  a **Release Candidate opt-in** selected explicitly with `--transport
  wireguard`. Explicit `--transport singbox` is the fallback/rollback. The
  decision closes the default-switch/GA question without flipping the default,
  requiring physical evidence that is not available, or making a GA Release.
- **Applies to:** macOS Gateway only. The explicit HTTP proxy remains the
  supported Core mode and the safest workflow.

## 1. Current backend labels and prerequisites

| | WireGuard (Release Candidate, opt-in) | SingBox (Beta compatibility) |
| --- | --- | --- |
| CLI selection | `proxybot gateway start --transport wireguard` (explicit only) | `proxybot gateway start --transport singbox`, or unchanged default `proxybot gateway start` (MIN-26 decision keeps default) |
| Maturity | Release Candidate, opt-in (MIN-26 decision: no GA/default switch) | Beta compatibility; legacy default retained |
| Privileges | Current desktop user; no root required | Root (`sudo`) for TUN/pf/sing-box supervision |
| Platform | Rust-native WireGuard data plane; no TUN/pf/launchd | macOS TUN/pf; optional LaunchDaemon service |
| External binary | None | User-supplied sing-box v1.14.4-compatible built with `-tags with_gvisor`; GPL-3.0, **not bundled, redistributed or modified**; operator owns GPL compliance |
| Identity | Transport-confirmed WireGuard public key | TUN source IP inference; never transport-confirmed |
| Traffic policy | IPv4 TCP/80 and TCP/443 captured; UDP/53 to the server tunnel IP relayed (`dns=relay/uninspected`); other UDP including QUIC blocked/uninspected; IPv6 blocked; `--block-quic` is unsupported and rejected | HTTP/HTTPS captured; DNS/UDP direct/uninspected by default; `--block-quic` blocks UDP/443; per-class counters unknown; IPv6 unsupported |
| Persistent state | `<data-dir>/wireguard/peers.json`, `<data-dir>/wireguard-daemon/state.json`, device rows in SQLite | `/tmp/proxybot-gateway/state.json`, `/tmp/proxybot-gateway/instances/<instance>/`, SQLite device rows |
| Exclusivity | Engine-owned host-wide durable lease | Same engine-owned host-wide durable lease |

Canonical labels live in `proxybot_core::TransportId::display_label()` and
`maturity()`; engine, CLI help and the Web UI reuse the same words:
`SingBox (Beta compatibility)` and `WireGuard (Release Candidate, opt-in)`.

## 2. Exclusivity model (W1)

Two advisory file locks under `/tmp` arbitrate the single Gateway instance on
one host, because the root sing-box supervisor and the unprivileged WireGuard
daemon use different state directories:

- `/tmp/proxybot-gateway-backend.transition` — short-lived transition gate
  held for a whole `gateway start` (preflight, spawn, readiness wait). A
  concurrent start fails fast with `another gateway start is already in
  progress`.
- `/tmp/proxybot-gateway-backend.lease` — durable backend lease held by the
  running owner for its whole lifetime:
  - `singbox-supervisor` in `gateway_run::supervise` (held until the supervisor
    exits, including error and cleanup paths);
  - `wireguard-transport` in `WireGuardTransport::start` (held in the active
    runtime and dropped only after `stop` has stopped the runtime; the daemon
    child process acquires it before binding UDP).

Both use atomic non-blocking `flock(LOCK_EX | LOCK_NB)`: at most one holder
across threads and processes. The lease file's record contains only
`backend`, `owner` label, `pid`, optional `instance_id` and `acquired_at_ms`
(JSON, mode 0666 so both root and the desktop user can open it; no keys,
tokens, peer state or traffic). A crashed holder releases `flock`
automatically; a leftover record is ignored whenever the lock is free. The
lease file path is cross-user by design; `/tmp` is sticky and the files are
opened with `O_NOFOLLOW` and regular-file checks. A stale lease file created by
another user with unusable permissions is reported as unavailable, never as
free; remove it while no Gateway is running.

The older per-backend state-file checks (`singbox_active()`,
`wireguard_daemon::is_running()`, daemon/supervisor ownership) remain as
advisory diagnostics and for cleanup/stop ownership. They are not the
authoritative exclusion: `start` always acquires the transition gate and the
durable lease, and `preflight` reports an unavailable/unreadable lease as not
ready rather than success. `--transport singbox` and
`--transport wireguard` never run in parallel for the same instance; a second
start (including concurrent tries) fails with a typed lease-conflict error.

## 3. Compatibility doctor

`proxybot gateway doctor [--transport singbox|wireguard] [--singbox <PATH>]
[--wg-state <FILE>] [--tun <NAME>] [--block-quic]` renders the engine's typed
non-printing report (`proxybot_engine::gateway::doctor`). It checks:

- effective backend and whether it came from the legacy default or an explicit
  selection (with maturity labels);
- engine-owned lease occupancy and legacy state files;
- SingBox: root, default interface/LAN detection, TUN presence (never created),
  pf (only inspected when already root), external sing-box availability
  (stat/executable bit only; **never executed**, including a user-supplied
  `--singbox` path), and an explicit `UNKNOWN` version/build-tag check with the
  `v1.14.4-compatible` + `-tags with_gvisor` hint;
- WireGuard: no-root status, peer-state preflight (no key material read or
  printed), `--block-quic` rejection matching real preflight;
- LaunchDaemon delegation, local capture proxy listener, and migration/rollback
  hints.

Statuses are typed: `OK`, `INFO`, `WARN`, `UNKNOWN`, `BLOCKED`. `UNKNOWN` is
never rendered as success and makes `fully_verified=false`; anything that
cannot be checked is `UNKNOWN`, not `OK`. The doctor does not start/stop a
backend, acquire the durable lease, create a TUN interface, install pf rules or
execute arbitrary user paths. `gateway start` still performs its own
authoritative preflight and lease acquisition.

## 4. Migration matrix: which device/network should use which backend

Use **WireGuard Release Candidate opt-in** when:

- the test device can import a WireGuard config/QR (iOS/Android/macOS/Windows
  WireGuard clients) and you want no root/TUN/pf/sing-box on the Mac;
- transport-confirmed device identity (public key) is needed and the device
  accepts `AllowedIPs = 0.0.0.0/0` with IPv4-first routing;
- the fail-closed policy is acceptable: only UDP/53 to the server tunnel IP is
  relayed, other UDP including QUIC is dropped, IPv6 is blocked;
- the operator is explicitly choosing `--transport wireguard`; the MIN-26
  decision (ADR-0020) keeps automatic default switching off.

Use **SingBox Beta compatibility** when (current retention cases):

- the device cannot run a WireGuard client and must use the Wi-Fi **gateway**
  (TUN) path, including devices/apps that only work with transparent TUN
  forwarding;
- per-device source-IP routing (`--devices <file>`) or the existing
  `--block-quic`/QUIC direct-vs-blocked policy is required;
- the operator relies on the existing LaunchDaemon service workflow or the
  established `/tmp/proxybot-gateway` supervisor state/recovery behavior;
- an existing Beta user needs the current behavior unchanged while testing
  WireGuard; keep the Beta compatibility backend until the exit criteria below
  are satisfied.

Use the **explicit HTTP proxy** (Core) when the device can set an HTTP proxy;
it remains the supported default and avoids both Gateway stacks.

## 5. Data ownership and preservation

Switching backends changes only which transport starts. It does not rewrite,
delete or migrate the following:

| Data | Location | Owner/mutation | Effect of switching |
| --- | --- | --- | --- |
| WireGuard peers (server key, peer public keys/AllowedIPs, listen port) | `<data-dir>/wireguard/peers.json` | `proxybot gateway peer add/rotate/revoke/...` only | Not rewritten by sing-box start/stop or by lease changes; device private keys are one-time delivery and not persisted |
| WireGuard daemon status | `<data-dir>/wireguard-daemon/state.json` | owned daemon heartbeat; removed on clean stop | Sanitized status; stop/start recreates; no keys or traffic bodies |
| Device registry | SQLite `devices` table (`proxybot-engine` additive migration) | `observe_observation` from verified handoffs | Rows for both transports may coexist; transport/identity_source/confidence are preserved |
| Capture history | SQLite `requests`, `ws_frames`, `tls_attempts` | capture runtime/engine store | Append-only capture; switching does not clear or rewrite |
| Legacy Gateway state | `/tmp/proxybot-gateway/state.json` and `instances/<instance>/` | sing-box supervisor; stop/recovery | Serde defaults keep old state reading (`block_quic`, `handoff_generation`, `handoff_file` absent => old defaults); WireGuard start does not touch it |
| Handoff key | default handoff file | supervisor/daemon lifecycle; instance-scoped cleanup | Rotated per instance; old cleanup only removes its own instance |
| Engine backend lease | `/tmp/proxybot-gateway-backend.lease`, `.transition` | engine lease module | Metadata only; stale file ignored when no lock is held; safe to leave while idle |

WireGuard schema and legacy Gateway state are not converted into each other.
The device registry keeps separate identity keys (`wireguard_identity_key`,
`tun_identity_key`); the engine's SQLite migrations are additive and read old
databases forward. The existing legacy-state compatibility unit tests in
`gateway::run::tests` remain in place.

## 6. Repeatable switch, downgrade and rollback steps

### A. WireGuard -> SingBox Beta compatibility (explicit downgrade/rollback)

1. Stop the active Gateway: `proxybot gateway stop` (WireGuard daemon) or
   `sudo proxybot gateway stop` (sing-box supervisor). Repeated stop is safe;
   the durable lease is released when the owner exits.
2. Confirm no backend is active: `proxybot gateway status` and
   `proxybot gateway doctor` should not report a held backend lease. Do not
   start a second backend while a lease is held.
3. Ensure `proxybot start` is running on `127.0.0.1:8088` (the local capture
   proxy is required by the SingBox start path).
4. Ensure the external sing-box v1.14.4-compatible binary (with
   `-tags with_gvisor`, GPL-3.0, not bundled) is installed or pass
   `--singbox <PATH>`; `gateway doctor --transport singbox` shows binary
   availability and marks version/build tags `UNKNOWN` for manual confirmation.
5. Start explicitly: `sudo proxybot gateway start --transport singbox`
   (the unchanged default `sudo proxybot gateway start` also selects
   SingBox Beta compatibility while the default remains unchanged).
6. On the device, set Wi-Fi **gateway** to the Mac LAN IP and turn HTTP proxy
   off; restore Wi-Fi automatic when finished.

No WireGuard peer state, device rows or capture history is deleted or
rewritten. Repeating this sequence after switching back to WireGuard is safe.

### B. SingBox Beta compatibility -> WireGuard Release Candidate opt-in

1. Stop the active Gateway: `sudo proxybot gateway stop`; confirm `gateway
   status`/`gateway doctor` show no held lease.
2. Ensure `proxybot start` is running; the WireGuard handoff targets the local
   adapter on `127.0.0.1:8089`.
3. If needed, initialize peer state:
   `proxybot gateway peer add "Phone" --qr terminal --state <FILE>`; keep the
   one-time config/QR delivery (private key is not persisted or shown again).
   `gateway peer` only touches the WireGuard peer file, not legacy Gateway state
   or SQLite history.
4. Start explicitly: `proxybot gateway start --transport wireguard
   [--wg-state <FILE>] [--wg-handoff ADDR] [--wg-dns-upstream ADDR]
   [--wg-bind IP]`. `--block-quic` is rejected; the WireGuard policy is already
   fail-closed.
5. Import the generated WireGuard config/QR on the device; turn the device
   Wi-Fi gateway/HTTP proxy settings back to automatic/manual-off as needed.
6. Leave the device Wi-Fi in automatic mode before stopping the Gateway.

### C. MIN-26 decision — no default change (ADR-0020)

The MIN-26 decision (2026-12-27) keeps Gateway **Beta** and keeps
`LEGACY_DEFAULT_TRANSPORT = TransportId::SingBox` / default `gateway start`
argument `singbox`. WireGuard stays Release Candidate opt-in; explicit
`--transport singbox` remains the fallback/rollback to Beta compatibility, and
the data-preservation steps above still apply. No GA/default switch or stable
Gateway Release is claimed. If a future decision revisits GA/default switching,
it must re-open the complete physical iPhone/Android/desktop WireGuard matrix,
the remaining hardening/legal gates and a new ADR; the physical evidence gap is
recorded as uncovered and is non-blocking only for the open-source community
Beta/Preview under ADR-0020.

## 7. Deprecation or extraction evaluation

Options considered for SingBox Beta compatibility:

1. **Keep in-tree (chosen).** Continue as an explicit Beta compatibility
   backend with the engine-owned lease and typed doctor. It is still promised
   by the Beta docs and needed for Wi-Fi-gateway devices, `--devices` routing,
   `--block-quic` semantics and existing LaunchDaemon users. No evidence in
   this issue shows that all users have migrated or that these scenarios are
   covered elsewhere.
2. **Extract to an optional sidecar/component later.** Requires a new owner,
   packaging/distribution plan for the external GPL-3.0 sing-box, stable
   lifecycle/handoff/doctor contract, and migration evidence. Not performed
   here; no new dependency or separate component is added.
3. **Deprecate/remove now.** Rejected: there is no usage/migration evidence,
   and removing it would break documented Beta paths (and the acceptance
   requirement not to delete promised compatibility without evidence).

Exit criteria before any future deprecation/extraction: a future GA decision
(the MIN-26 decision keeps Beta/RC opt-in) and documented default behavior;
measured migration/usage evidence; WireGuard
parity or an explicit alternative for TUN-only devices, per-device routing,
QUIC policy and launchd service; updated docs/ADRs and release/legal plan.
Until then, both backends stay and share one engine lease.

## 8. Verification and limits

- Engine tests: exclusive/cross-process lease and concurrent starts, default
  not flipped, preflight/doctor true/false/unknown, migration/data preservation
  and existing root/state recovery/fake-transport tests.
- Lite tests: core/engine parity of maturity labels, doctor rendering
  (`UNKNOWN` never `OK`), CLI/Web label expectations.
- Release CLI smoke: `gateway doctor` output, help labels, forbidden user-path
  execution, no secret printing, explicit WireGuard start/stop while SingBox
  start is refused, and post-rollback data checks. See
  `docs/status/evidence/min29/`.
- Not claimed: physical-device validation (MIN-24 matrix remains
  BLOCKED/UNEXECUTED and is recommended Canceled/non-blocking for community
  Preview), MIN-26 default switch or GA (decision keeps Beta/RC opt-in),
  root/LaunchDaemon live start in this environment, or sing-box version
  execution by the doctor. The doctor intentionally reports unverifiable
  checks as `UNKNOWN`.
