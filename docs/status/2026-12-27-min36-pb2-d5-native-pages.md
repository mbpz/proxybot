# MIN-36 (PB2-D5) — Devices / Gateway / Setup typed engine API and pure page models

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-d5-native-pages` at
  `.agents/worktrees/dsh-pb2-d5-native-pages`
- **Base:** `main@c6b9b2f35bc35afb663e3fb6195b79fb6eab34fe`
- **Status:** **D5-A/D5-B/D5-C engine/core + pure page-model phase complete;
  shared Desktop wiring intentionally deferred to the post-D4 supervisor
  phase. NOT Done, not a release, no physical-device claim.**
- **Isolation:** only `crates/proxybot-core/src/**`,
  `crates/proxybot-engine/src/**`, and new `desktop/src/d5_*.rs` files were
  edited/added. Shared Desktop files owned by D4
  (`bridge.rs`, `app.rs`, `components.rs`, `engine_backend.rs`, `tests.rs`,
  `navigation.rs`, `diagnostics.rs`, `redaction.rs`) were not edited;
  `minimal/` and MIN-38 release scripts were not edited. No main, push, Linear,
  tag or Release change was made.

## 0. Result

| Work item | Result |
| --- | --- |
| D5-A audit | Existing Device `ListDevices`/`Device` + `RenameDevice`/`RevokeDevice`/`DeleteDevice` already cross typed Engine/SQLite; Gateway had status but no typed Engine control; WireGuard peer manager and `PeerDelivery` existed but no Engine-level typed admin command. Gaps filled below. |
| D5-B control/secrets | `GatewayControlRequest` requires explicit `confirmed`; `Engine::execute(Command::GatewayControl)`/`control_gateway` dispatches through a host-injected provider on a single-flight off-worker boundary. No process spawning or lease bypass in Engine; provider errors/panics never become success. `GatewayPeerAdmin` returns only typed summaries/rotation or the existing zeroizing, redacted, non-serializable `PeerDelivery`; no global secret cache. |
| D5-C pages | New pure `desktop/src/d5_models.rs` + `d5_render_fixture.rs`: Devices evidence/filter/detail/rename-notes/revoke/delete, Gateway health/counters/recovery/timeline/start-stop confirmation, Setup proxy/CA display-copy-clear and one-time peer config/QR. |
| Verification | `cargo test --locked --manifest-path crates/Cargo.toml` PASS; targeted D5 engine tests 3 PASS; D5 page harness 4 PASS; `cargo clippy ... -D warnings` PASS; `cargo fmt --check` PASS; `minimal` `cargo check` PASS. |
| Deferred | Shared D4/Desktop bridge wiring, real rune views for D5 pages, platform Gateway control provider wiring/real start-stop, physical WireGuard handset/PC validation, D5 Done. |

## 1. D5-A — Typed Engine API audit and additions

### Existing APIs audited (kept compatible)

- `Query::ListDevices` and `Query::Device { device_id: String }` return
  `DeviceRecord` including notes/status/revocation/history fields.
- `Command::RenameDevice { device_id, display_name, notes }`,
  `Command::RevokeDevice`, `Command::DeleteDevice` remain the Lite/Web-compatible
  command surface. Existing variants were not changed.
- `Query::GatewayStatus` remains served by the off-worker status provider and
  returns `GatewayUiStatus` with health, transport, policy, counters, peers,
  lifecycle, recovery, errors and timeline.
- `gateway::wireguard_peer::WireGuardPeerManager` remains the source of truth
  for server/peer keys, state permissions, endpoint hints, device config/QR
  rendering and one-time `PeerDelivery`.

### Added typed Gateway control

`crates/proxybot-core/src/gateway.rs`:

- `GatewayControlAction::{Start, Stop}`.
- `GatewayControlRequest { action, transport, confirmed }`; unconfirmed is the
  default and `.confirm()` is explicit.
- `GatewayControlOutcome::{Started { transport, instance_id, supervisor_pid,
  delegated_to_launchd, warnings }, Stopped { transport, already_stopped,
  stale_recovery, warnings }}`. Absent IDs are `None`, never invented; callers
  must re-query `GatewayStatus` for health/counters/recovery.

`crates/proxybot-core/src/contract.rs`:

- `Command::GatewayControl { request }` and
  `CommandResult::GatewayControl(GatewayControlOutcome)`.
- `CoreError::ConfirmationRequired { action }` maps to `InvalidInput` and has a
  clear `Display` message.

`crates/proxybot-engine/src/api.rs`:

- `EngineConfig::gateway_control: Option<GatewayControlProvider>` with
  `with_gateway_control(...)`; provider is
  `Arc<dyn Fn(GatewayControlRequest) -> Result<GatewayControlOutcome, CoreError> + Send + Sync>`.
- `Engine::execute(Command::GatewayControl { .. })` and
  `Engine::control_gateway(request)` call a single-flight off-worker control
  boundary (`proxybot-gateway-control` thread). Concurrent calls receive typed
  `Busy { capacity: 1 }`; missing provider is typed `Unsupported`; lifecycle
  rejection returns `Cancelled`/`Closed`/`Internal`; provider error is
  propagated unchanged; a panic becomes `Internal` (never success).
- The Engine never spawns or kills a system process itself and never reads
  platform Gateway state. The provider is a host-injected boundary. A future
  Desktop/Lite adapter must inject a provider that calls only the existing
  lease-/privilege-enforcing `gateway::run` / `wireguard_daemon` control paths
  (which already acquire the shared transition gate/durable backend lease and
  enforce root/ownership checks). No arbitrary restart action is exposed.
- Gateway control outcomes do not mutate the `GatewayStatus` truth source;
  status/counters/recovery change only through a fresh status query/event.

### Added WireGuard peer administration

New `crates/proxybot-engine/src/gateway/peer_admin.rs` (portable, no Rune):

- `PeerAdminCommand::{List, Add, Rename, Revoke, Reissue, RotateKey,
  RotateServer, EndpointHints}`.
- `PeerAdminResponse::{Peers, Peer, Delivery, ServerRotation, EndpointHints}`;
  `Delivery` wraps the existing `PeerDelivery` directly (no copy/serialize).
- `GatewayPeerAdmin::execute(command, current_lan_ip, confirmed)` opens the
  explicit state file on every call (no global cache), validates
  confirmation for `Add`/`Revoke`/`Reissue`/`RotateKey`/`RotateServer`, and
  returns `ConfirmationRequired` without touching state when unconfirmed.
  Missing state + `List`/`EndpointHints` returns empty; `Add` initializes only
  an explicit state path. No arbitrary process management is exposed.

The existing `PeerDelivery` remains `#[must_use]`, non-Clone, non-Serialize,
uses `SecretString` backed by `Zeroizing<String>` for private key/config/QR
payloads, zeroizes on drop and prints `<redacted>` in `Debug`; existing
`WireGuardError` messages contain no private key/config/QR. `PeerSummary`
contains only public metadata.

## 2. D5-B — Confirmations, sensitive round-trips and no fake success

- **Confirmation at the Engine boundary:** `GatewayControlRequest` without
  `confirmed=true` returns `CoreError::ConfirmationRequired` before the
  provider is called. `GatewayPeerAdmin` similarly refuses unconfirmed
  `Add`/`Revoke`/`Reissue`/`RotateKey`/`RotateServer`.
- **Confirmation in page state:** `D5Confirmation` has `request -> confirm ->
  take`; `take` accepts only the confirmed matching action and clears pending
  state. `DevicesPage`/`GatewayPage`/`SetupPage` expose request/confirm/cancel
  and only return a typed command after successful `take`.
- **Truthful Gateway state:** page models preserve `counters_status`
  (`live`/`stale`/`unknown`/`unavailable`) and `None` counters render as
  `unknown` (never zero); `age_ms` is exposed; `recovery` errors/timeline are
  rendered; control outcomes only record the typed outcome string and never
  change health or recovery. Engine tests verify status remains the provider's
  value after fake start/stop; provider errors propagate; no provider is
  `Unsupported`.
- **Secrets:** page `SetupPage` holds at most one `OneTimePeerReveal` (bounded
  cache of one; a new reveal drops/zeroizes the previous). Config/QR accessors
  return data only after explicit show; copy is only available after show;
  `clear_peer_delivery` drops the delivery; `Debug`/render lines contain
  `<redacted>`/no secret. No peer secret enters `GatewayUiStatus`, page
  metadata, peer summaries, error messages, status or diagnostics. CA PEM is
  public but is likewise shown/copied only after explicit show and cleared by
  dropping it.
- **No physical claim:** all QR/config tests use generated local state and
  synthetic/public fixtures; no phone/PC connected or scanned. Real WireGuard
  handset/PC interoperability remains MIN-24.

## 3. D5-C — Pure page models and render fixtures

New files (all `desktop/src/d5_*.rs`; not wired into `main.rs` or shared D4
files):

- `d5_models.rs`: `DevicesPage`, `DeviceRow`, `DeviceDetail`, `DeviceEvidence`
  (`Confirmed`/`Inferred`/`Unknown` plus revoked history), `DeviceFilter`,
  `D5DeviceCommand`; `GatewayPage`, `GatewayModel`, `GatewayPeerModel`,
  `GatewayTrafficModel` with `GatewayCounterStatus`; `SetupPage`, `SetupModel`,
  `SetupPeerRow`, one-time reveal; shared `D5Confirmation` and
  `D5DangerousAction`; deterministic `render_lines()` methods and tests.
- `d5_render_fixture.rs`: deterministic fixtures for Device `all`/`confirmed`/
  `inferred`/`unknown`/`revoked_history`/`detail`/`revoke_confirmation`,
  Gateway `running`/`stopped`/`stale`/`error`, and Setup proxy/CA/peer-list;
  fixture tests assert the required state labels and absence of private
  certificate/secret values.

Page coverage:

- Devices: three device identity classes, unknown/unregistered source rows,
  revoked history retained after revoke, detail notes, rename/notes validation,
  revoke/delete confirmation, engine-result apply methods (no optimistic
  mutation before apply), error display.
- Gateway: WireGuard/Sing-box transport labels and maturity (WireGuard Release
  Candidate opt-in; SingBox Beta compatibility via core `display_label`),
  running/stopped/stale/error, policy/counters/None-as-unknown/age, peers,
  lifecycle, recovery errors and timeline, start/stop confirmed requests,
  outcome/error apply, fresh status replacement.
- Setup: proxy ports/LAN/QUIC, CA URL/page/certificate explicit show/copy/
  clear, peer list metadata, peer add/revoke/reissue/rotate commands through
  confirmation, one-time peer config/QR explicit show/copy/clear and bounded
  reveal replacement.

## 4. Compatibility and isolation

- Existing `Command::ClearCaptures`, `RenameDevice`, `RevokeDevice`,
  `DeleteDevice` and all existing Lite/Web call sites are unchanged. The new
  core enum variants are additive; `minimal/` compiles against the changed core
  (`cargo check --locked --manifest-path minimal/Cargo.toml` PASS).
- No Rune dependency enters core/engine; new engine peer admin is portable and
  uses existing `gateway::wireguard_peer`.
- D4 shared Desktop files, `minimal/`, MIN-38 release scripts and existing
  migration evidence were not modified.
- The D5 page files are not compiled into the desktop binary yet by design;
  they were compiled/tested in an external temporary harness (see evidence)
  and are ready for D4/shared wiring review. No Rune rendering or headless
  desktop gate is claimed for D5.

## 5. Verification and evidence

Commands (status/evidence captured under `docs/status/evidence/min36/`):

```sh
cargo test --locked --manifest-path crates/Cargo.toml
cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib d5_tests
cargo clippy --locked --manifest-path crates/Cargo.toml -p proxybot-core -p proxybot-engine --all-targets -- -D warnings
cargo fmt --manifest-path crates/Cargo.toml --check
cargo check --locked --manifest-path minimal/Cargo.toml
```

Observed results:

- Full `crates` suite: core unit 3 + contract 18; engine lib 177 passed /
  6 ignored; engine integration suites 5+1+1+3+7+5+8+2 passed (1 helper
  ignored in gateway lease); D5 engine tests are included (3 passed).
- Targeted `proxybot-engine --lib d5_tests`: 3 passed.
- External D5 page harness: 4 passed (3 `d5_models` + 1 `d5_render_fixture`).
- Clippy core/engine with `-D warnings`: PASS. Format check: PASS. Minimal
  crate check: PASS.
- No physical device/network or real Gateway start/stop/sign/notarization was
  executed.

Evidence includes:

- `environment.txt` — base/worktree/toolchain and committed file scope.
- `crates-full-tests.txt`, `engine-d5-tests.txt`,
  `d5-model-harness-tests.txt`, `d5-model-harness-command.txt`, `clippy.txt`,
  `fmt-check.txt`, `minimal-check.txt`, `secret-scan.txt`.
- `scope.txt`, `blockers.txt`, `MANIFEST.sha256`.

## 6. Blockers / deferred / not claimed

| Item | Status |
| --- | --- |
| Shared D4/Desktop bridge, navigation, Rune views and wiring D5 page models | **DEFERRED** to supervisor-assigned second phase after D4 merge; forbidden shared files untouched |
| Real platform Gateway control provider wiring/actual start/stop | **NOT WIRED / NOT EXECUTED**; Engine has typed confirmed provider boundary and tests use a fake provider; no process is spawned by Engine; provider must call existing lease/privilege-enforcing paths |
| Real Gateway recovery/start/stop with root/TUN/pf/launchd or WireGuard daemon | **BLOCKED / NOT RUN** (existing engine tests only; no root/system mutation in D5) |
| Physical phone/PC WireGuard QR/config onboarding and handshake | **BLOCKED**, owned by MIN-24; D5 only generates and inspects local configs/QR |
| Real Rune D5 UI rendering/headless D5 evidence | **NOT RUN**; no shared desktop wiring in this phase |
| D5 Done / release / GA / MIN-26 default switch | **NOT DONE**; no main/push/Linear/tag/Release changes |

The D5-A/B/C engine/core and pure page-model phase stops for supervisor
review.
