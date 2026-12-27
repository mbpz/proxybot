# MIN-36 (PB2-D5) — Devices / Gateway / Setup typed engine API and pure page models

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-d5-native-pages` at
  `.agents/worktrees/dsh-pb2-d5-native-pages`
- **Base / merge:** D5-A/B/C foundation was implemented from
  `main@c6b9b2f35bc35afb663e3fb6195b79fb6eab34fe` and accepted/merged into
  `main` at `1954f91`/`aa7a468`. Phase 2 is implemented on branch
  `dsh/pb2-d5-native-pages` after merging the accepted D4/MIN-37
  `main@37f28ea200b587b21d093963a40eeb917d6e34e1`; the supervisor independently
  verified and merged it into `main` at `1d9dcb4`.
- **Status:** **Phase 2 shared Desktop wiring, real Rune views, real
  EngineBackend D5 paths and release-binary D5 headless/perf gates are
  implemented, independently verified and merged into `main`.** **MIN-36 is
  Done**. It is not a release, and no physical-device or real root/Gateway
  start-stop claim is made.
- **Isolation:** sections 1–6 below describe the historical Phase 1
  foundation and its isolation. Phase 2 (section 7) intentionally edits the
  shared Desktop files `bridge.rs`, `app.rs`, `components.rs`,
  `engine_backend.rs`, `lifecycle.rs`, `main.rs`, `d5_models.rs` and
  `d5_render_fixture.rs`, adds `desktop/src/d5_bridge.rs`,
  `desktop/src/d5_runtime_tests.rs` and the D5 headless script/gate, and
  updates this report and `docs/status/evidence/min36/phase2/**` plus the
  MIN-36 evidence manifest. D4 `traffic.rs`/MIN-37 evidence are not modified;
  `minimal/`, MIN-38 release scripts and `desktop/Cargo.toml` are untouched.
  No main, push, Linear, tag or Release change is made by this phase.

## 0. Result

| Work item | Result |
| --- | --- |
| D5-A audit | Existing Device `ListDevices`/`Device` + `RenameDevice`/`RevokeDevice`/`DeleteDevice` already cross typed Engine/SQLite; Gateway had status but no typed Engine control; WireGuard peer manager and `PeerDelivery` existed but no Engine-level typed admin command. Gaps filled below. |
| D5-B control/secrets | `GatewayControlRequest` requires explicit `confirmed`; `Engine::execute(Command::GatewayControl)`/`control_gateway` dispatches through a host-injected provider on a single-flight off-worker boundary. No process spawning or lease bypass in Engine; provider errors/panics never become success. `GatewayPeerAdmin` returns only typed summaries/rotation or the existing zeroizing, redacted, non-serializable `PeerDelivery`; no global secret cache. |
| D5-C pages | New pure `desktop/src/d5_models.rs` + `d5_render_fixture.rs` plus permanent `desktop/tests/d5_model_harness.rs` (Cargo auto-discovered, `#[path]` includes both modules without modifying shared `main.rs`/D4 files): Devices evidence/filter/detail/rename-notes/revoke/delete, Gateway health/counters/recovery/timeline/start-stop confirmation, Setup proxy/CA display-copy-clear and one-time peer config/QR. |
| Verification | `cargo test --locked --manifest-path crates/Cargo.toml` PASS; targeted D5 engine tests 3 PASS; permanent `desktop --test d5_model_harness` 4 PASS; core/engine and desktop test clippy `-D warnings` PASS; desktop/crates `fmt --check` PASS; `minimal` `cargo check` PASS. |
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
- `desktop/tests/d5_model_harness.rs` (new, user-owned test file): permanent
  Cargo-discovered integration test using
  `#[path = "../src/d5_models.rs"]` and
  `#[path = "../src/d5_render_fixture.rs"]`. It compiles/runs the 4 model and
  render-fixture tests from the normal desktop crate target without touching
  `desktop/Cargo.toml`, `main.rs` or any D4-owned file.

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

### Redaction boundary for the future shared adapter

`D5ModelError` and the page models' `last_error: Option<String>` values are
untrusted display text from the current pure phase. **Before any future shared
UI, diagnostics, toast/status, error panel or persisted log consumes
`last_error`, the shared adapter MUST pass it through the D3
`RedactedText`/`redact_text` choke point.** The D5 module documents this at its
top and intentionally has no shared redaction import yet; no shared
UI/diagnostics wiring exists in this phase, so this is a required integration
condition, not a claim that redaction is already connected.

## 4. Compatibility and isolation

- Existing `Command::ClearCaptures`, `RenameDevice`, `RevokeDevice`,
  `DeleteDevice` and all existing Lite/Web call sites are unchanged. The new
  core enum variants are additive; `minimal/` compiles against the changed core
  (`cargo check --locked --manifest-path minimal/Cargo.toml` PASS).
- No Rune dependency enters core/engine; new engine peer admin is portable and
  uses existing `gateway::wireguard_peer`.
- D4 shared Desktop files, `minimal/`, MIN-38 release scripts and existing
  migration evidence were not modified.
- The D5 page files are not linked into the desktop **binary production
  modules** yet by design (shared `main.rs` remains D4-owned). They are
  permanently compiled and tested by the Cargo-discovered
  `desktop/tests/d5_model_harness.rs` target; a future D4/supervisor wiring
  phase still owns views/navigation/runtime integration. No Rune rendering or
  headless desktop gate is claimed for D5.
- The future shared adapter must apply D3 `RedactedText`/`redact_text` to every
  page-model `last_error` before UI/diagnostics/status/log consumption (not
  wired/claimed in this phase).

## 5. Verification and evidence

Commands (status/evidence captured under `docs/status/evidence/min36/`):

```sh
cargo test --locked --manifest-path crates/Cargo.toml
cargo test --locked --manifest-path crates/Cargo.toml -p proxybot-engine --lib d5_tests
CARGO_TARGET_DIR=/private/tmp/min50-crates-target cargo test --locked --manifest-path desktop/Cargo.toml --test d5_model_harness
cargo clippy --locked --manifest-path desktop/Cargo.toml --test d5_model_harness -- -D warnings
cargo fmt --manifest-path desktop/Cargo.toml --check
cargo clippy --locked --manifest-path crates/Cargo.toml -p proxybot-core -p proxybot-engine --all-targets -- -D warnings
cargo fmt --manifest-path crates/Cargo.toml --check
cargo check --locked --manifest-path minimal/Cargo.toml
```

Observed results:

- Full `crates` suite: core unit 3 + contract 18; engine lib 177 passed /
  6 ignored; engine integration suites 5+1+1+3+7+5+8+2 passed (1 helper
  ignored in gateway lease); D5 engine tests are included (3 passed).
- Targeted `proxybot-engine --lib d5_tests`: 3 passed.
- Permanent `desktop --test d5_model_harness` (standard Cargo target, no
  Cargo.toml modification): 4 passed (3 `d5_models` + 1
  `d5_render_fixture`), executed with
  `CARGO_TARGET_DIR=/private/tmp/min50-crates-target`.
- Clippy core/engine and desktop test target with `-D warnings`: PASS. Desktop
  and crates format checks: PASS. Minimal crate check: PASS.
- No physical device/network or real Gateway start/stop/sign/notarization was
  executed.

Evidence includes:

- `environment.txt` — base/worktree/toolchain and committed file scope.
- `crates-full-tests.txt`, `engine-d5-tests.txt`,
  `d5-model-harness-tests.txt`, `d5-model-harness-command.txt`,
  `desktop-clippy.txt`, `desktop-fmt-check.txt`, `clippy.txt`,
  `fmt-check.txt`, `minimal-check.txt`, `secret-scan.txt`.
- `scope.txt`, `blockers.txt`, `MANIFEST.sha256`.

## 6. Blockers / deferred / not claimed

| Item | Status |
| --- | --- |
| Shared D4/Desktop bridge, navigation, Rune views and wiring D5 page models | **DEFERRED** to supervisor-assigned second phase after D4 merge; forbidden shared files untouched |
| D3 `RedactedText` boundary for page-model `last_error` before future shared UI/diagnostics/status/log use | **NOT WIRED / REQUIRED CONDITION**; current phase only holds display strings; shared adapter must redact through `RedactedText`/`redact_text` before exposing/persisting them |
| Permanent repository test coverage for D5 page models/fixtures | **ADDED** `desktop/tests/d5_model_harness.rs` (Cargo auto-discovered, no Cargo.toml change); 4 tests pass via standard desktop test target; production/shared binary wiring remains deferred |
| Real platform Gateway control provider wiring/actual start/stop | **NOT WIRED / NOT EXECUTED**; Engine has typed confirmed provider boundary and tests use a fake provider; no process is spawned by Engine; provider must call existing lease/privilege-enforcing paths |
| Real Gateway recovery/start/stop with root/TUN/pf/launchd or WireGuard daemon | **BLOCKED / NOT RUN** (existing engine tests only; no root/system mutation in D5) |
| Physical phone/PC WireGuard QR/config onboarding and handshake | **BLOCKED**, owned by MIN-24; D5 only generates and inspects local configs/QR |
| Real Rune D5 UI rendering/headless D5 evidence | **NOT RUN**; no shared desktop wiring in this phase |
| D5 Done / release / GA / MIN-26 default switch | **NOT DONE**; the supervisor merged only the D5-A/B/C foundation into main |

The D5-A/B/C engine/core and pure page-model foundation was accepted and
merged into `main`. MIN-36 remains In Progress until the post-D4 shared
Desktop wiring, real provider/UI integration and external validation are
completed.

## 7. Phase 2 — shared Desktop wiring (accepted on main)

**Result:** the D5 page models are now wired through the shared typed
`BridgeCommand`/`BridgeEvent`/`BridgeBackend` boundary into the production
Rune views. Devices/Gateway/Setup are no longer placeholders. A deterministic
runtime suite and a real `EngineBackend`/release-binary headless suite exercise
the shared path; existing D3/D4 gates and the release perf gate still pass.

### 7.1 Shared bridge and EngineBackend

- **New `desktop/src/d5_bridge.rs`:** typed D5 bridge DTOs
  (`D5DeviceRequest`, `D5DeviceData`, `D5DeviceCommandOutcome`,
  `D5SetupData`, `D5PeerAdminEvent`, `D5GatewayStatusEvent`,
  `D5GatewayControlResponse`, `D5BridgeEvent`). Safe peer metadata is
  `PeerSummary`; `PeerDelivery` is not placed in any Clone/Debug/Broadcast
  event.
- **`desktop/src/bridge.rs`:** `BridgeEvent::D5(Box<D5BridgeEvent>)`
  (non-coalescible), D5 `BridgeCommand` variants, default `BridgeBackend`
  methods (old mock/test backends remain source-compatible), backend worker
  request/reply kinds, and EngineBridge handling. One-time `PeerDelivery`
  moves from the backend reply through a dedicated bounded
  `std::sync::mpsc::sync_channel(1)` consumed by
  `EngineBridge::take_one_time_peer_delivery()`; only a safe
  `DeliveryReady { peer: PeerSummary }` is broadcast. A pending delivery is
  dropped/zeroized when cleared, the receiver is dropped at shutdown, or a new
  delivery replaces it. Backend errors are converted to `RedactedText` via
  `backend_error_message`.
- **`desktop/src/engine_backend.rs`:** real D5 queries/commands:
  `d5_device` uses `Query::ListDevices`/`Query::Device` plus
  `Command::RenameDevice`/`RevokeDevice`/`DeleteDevice`; `d5_gateway_status`
  uses `Query::GatewayStatus`; `d5_gateway_control` uses
  `Engine::control_gateway`; `d5_setup` uses `Query::Setup`, reads
  `<data_dir>/ca.pem`, and lists peers through `GatewayPeerAdmin`;
  `d5_peer_admin` uses the real `<data_dir>/wireguard/peers.json` state with
  `confirmed` passed through and the real LAN IP. Device/source/peer summaries
  and errors are cleaned through the D3 `redact_text` choke point.
- **Gateway provider boundary (macOS):** `EngineConfig` now receives a real
  `gateway_control_provider(data_dir)`. It requires an existing executable
  `PROXYBOT_GATEWAY_HOST_PROGRAM`; otherwise it returns typed
  `CoreError::Unsupported` and never starts/restarts an arbitrary process.
  Start/stop delegates only to the existing lease/privilege-enforcing
  `gateway::run::start/stop` (SingBox, optional
  `PROXYBOT_SINGBOX_PROGRAM`) or
  `wireguard_daemon::start_detached/stop_detached` (WireGuard, state
  `<data_dir>/wireguard/peers.json`). Errors become typed `Unsupported`; no
  success is fabricated. Non-macOS platforms return typed `Unsupported`.

### 7.2 App, Rune views and sensitive-data lifecycle

- **`desktop/src/app.rs`:** `AppState` holds `DevicesPage`, `GatewayPage`,
  `SetupPage`, device rename/notes `TextEdit`s and peer-name `TextEdit`;
  typed load/select/filter/rename/confirm/peer/CA methods submit D5 bridge
  commands and apply events. `ApplyBridgeEvents` drains the one-time delivery
  channel after broadcast events and reveals it hidden.
- `ConfirmAction` is now `Clone + PartialEq + Eq` (not Copy) and includes
  `ConfirmAction::D5(D5DangerousAction)`; dangerous devices/gateway/peers
  reuse the existing `confirm-modal`/`confirm-confirm`/`confirm-cancel`
  modal, with typed payloads and no optimistic mutation.
- **`desktop/src/components.rs`:** replaced the Devices/Gateway/Setup
  placeholders with real Rune views using the D5 models:
  devices list/filter/detail/rename/notes/revoke/delete; gateway
  health/counters/recovery/timeline/peers/controls/outcome; setup proxy/CA,
  peer add/revoke/reissue/rotate-key/rotate-server and explicit one-time
  config/QR show/copy/clear. Control rows use `flex_wrap()` so actions do not
  overflow at narrow widths. Peer secret display nodes are below the action
  controls so long config/QR payloads cannot push buttons off-screen.
- **Redaction:** all D5 backend errors/status/diagnostic/snapshot-facing text
  passes through the shared `RedactedText`/`redact_text` boundary before
  display, toast, diagnostics or status persistence. No private key, peer
  config or QR enters status, diagnostics, Debug, Broadcast or committed
  evidence.
- **`desktop/src/lifecycle.rs` / `app.rs`:** `clear_d5_sensitive()` drops the
  one-time peer delivery and CA display on route change, disconnect,
  closing/closed, shutdown, Drop and lifecycle force-cleanup. A one-time
  `PeerDelivery` zeroizes on drop.

### 7.3 Tests, headless gate and real-backend coverage

- **`desktop/src/d5_runtime_tests.rs` (new, cfg(test)):**
  - 3 deterministic Rune runtime tests cover regular `920x720` and narrow
    `640x900` views. Devices cover confirmed/inferred/unknown/revoked history,
    filters, detail, rename+notes, revoke cancel/confirm and delete. Gateway
    covers running/stopped/stale/error/recovery/timeline/counters and
    confirmed start/stop: a typed provider permission error does not change
    health; stop records a typed outcome but health still comes from a fresh
    real status query. Setup covers CA show/copy/clear and peer add through
    the real WireGuard peer state manager, one-time delivery hidden by
    default, explicit config/QR show/copy/clear, re-add, and navigation
    cleanup. Peer status/diagnostics/tree do not contain `PrivateKey`.
  - 1 real `EngineBackend` runtime test seeds a verified device through
    `Engine::device_registry().observe_observation`, then exercises real
    List/Detail/rename+notes/revoke/delete, real Setup/CA, real
    `GatewayPeerAdmin::Add` producing a one-time `PeerDelivery` over the
    dedicated bridge channel, explicit config show, navigation cleanup, and
    real Gateway status plus the typed Unsupported start error when no host
    program is configured.
- **`desktop/scripts/d5-headless-script.json` + `d5-headless-gate.sh`
  (new):** drives the release binary on a fresh real temp profile per case:
  seeded verified device rename/revoke, real Gateway status with a typed
  Unsupported start error (the gate explicitly unsets host-program env),
  real CA show/clear, real peer Add + one-time delivery hidden by default,
  scratch-only explicit config show (deleted, not kept in evidence), clear
  before the final capture, and navigation cleanup. The final evidence tree
  and status contain no `PrivateKey`; the gate scans all emitted evidence
  for private-key markers.
- **Existing D3/D4 regression gates** (`headless-gate.sh`,
  `d4-traffic-gate.sh`, `release-perf-gate.py`) were rerun against the final
  release binary with unchanged scripts; D4 traffic remains regular
  `920x720` + narrow `640x520`.

### 7.4 Verification results (Phase 2)

Commands:

```sh
CARGO_TARGET_DIR=/private/tmp/min50-crates-target \
  cargo test --locked --manifest-path desktop/Cargo.toml
CARGO_TARGET_DIR=/private/tmp/min50-crates-target \
  cargo test --locked --manifest-path crates/Cargo.toml
CARGO_TARGET_DIR=/private/tmp/min50-crates-target \
  cargo check --locked --manifest-path minimal/Cargo.toml
CARGO_TARGET_DIR=/private/tmp/min50-crates-target \
  cargo clippy --locked --manifest-path desktop/Cargo.toml --all-targets -- -D warnings
CARGO_TARGET_DIR=/private/tmp/min50-crates-target \
  cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path desktop/Cargo.toml -- --check
cargo fmt --manifest-path crates/Cargo.toml -- --check
python3 -I desktop/scripts/check_rune_pin.py --no-source
CARGO_TARGET_DIR=/private/tmp/min50-crates-target \
  cargo build --release --locked --manifest-path desktop/Cargo.toml
desktop/scripts/headless-gate.sh <release-binary> <out>
desktop/scripts/d4-traffic-gate.sh <release-binary> <out>
python3 -I desktop/scripts/release-perf-gate.py <release-binary> <out>
desktop/scripts/d5-headless-gate.sh <release-binary> <out>
```

Observed results:

| Check | Result |
| --- | --- |
| Desktop bin tests | **39 passed**, 0 failed (includes 4 D5 runtime tests) |
| Permanent `d5_model_harness` target | **4 passed**, 0 failed |
| Full crates suite | PASS (core 3 + contract 18; engine lib **177 passed / 6 ignored**; all integration suites pass) |
| Minimal check | PASS |
| Desktop clippy `--all-targets -D warnings` | PASS |
| Crates clippy `--all-targets -D warnings` | PASS |
| Desktop/crates `fmt --check` | PASS |
| Rune pin check `--no-source` | PASS (`fe9b5cfd5409a32d66958d3ecad4645197ae2c75`; 39 crates, 0 blobs, 11 features) |
| D3 headless gate (real engine temp profile) | PASS |
| D4 traffic gate | PASS, regular `920x720` + narrow `640x520`, typed filters/detail/pause/older/export |
| Release perf gate | **MIN34_RELEASE_PERF_GATE_PASS** |
| D5 real headless gate (release binary) | PASS: devices rename/revoke, Gateway typed error, CA, peer add/hidden delivery/explicit show/cleanup/navigation, no secret in final evidence |

Release binary: `/private/tmp/min50-crates-target/release/proxybot-desktop-spike`,
58,417,424 bytes. Selected perf metrics from the final run:
setup 147 ms (budget 500), first poll 238 ms (budget 1000), input p95
11.589 ms / max 16.146 ms (budget 16.67/33.34), idle marginal CPU 0.01 s
(budget 0.10), idle RSS 192,233,472 bytes (budget 314,572,800), idle RSS
growth 278,528 bytes (budget 8,388,608), scripted frame p95 1.461 ms with
0 over-budget frames, scroll frame p95 2.077 ms with 0 over-budget frames,
scroll mounted rows 20 (budget 64), binary 58,417,424 bytes (budget
83,886,080). All gate statuses report real backend `proxybot-engine`, joined
bridges, stopped tasks and freed listener ports.

Phase 2 evidence lives under `docs/status/evidence/min36/phase2/`:
`d5-headless-gate.log` + `d5-headless/` (devices/gateway/peer-hidden/final/
navigated PNG/tree/status), `d3-regression/` (headless PNG/tree + gate log),
`d4-traffic-gate/` + `d4-traffic-gate.log`, `perf/` +
`release-perf-gate.log`, `desktop-tests.txt`, `crates-tests.txt`,
`desktop-clippy.txt`, `crates-clippy.txt`, `desktop-fmt.txt`,
`crates-fmt.txt`, `minimal-check.txt`, `rune-pin.txt`, `release-binary.txt`,
`environment.txt`, `scope.txt`, `secret-scan.txt`. The top-level
`docs/status/evidence/min36/MANIFEST.sha256` covers Phase 1 and Phase 2 files.

### 7.5 Phase 2 blockers / not claimed

| Item | Status |
| --- | --- |
| Real Gateway start/stop with a configured executable `PROXYBOT_GATEWAY_HOST_PROGRAM` and root/TUN/pf/launchd/WireGuard daemon | **BLOCKED / NOT RUN** in this environment. The provider wiring exists and requires that explicit program; the headless gate and real backend test verify the typed `Unsupported` error and truthful unchanged status when unset. Actual privileged start/stop/recovery remains external validation. |
| Physical phone/PC WireGuard QR/config onboarding and handshake | **BLOCKED**, owned by MIN-24. Only temporary generated local state and one-time config/QR display/copy/clear were exercised; no real device connected. |
| Live Gateway/TUN/WireGuard traffic producing device observations | **NOT RUN end-to-end** here. The real registry query/commands were exercised on a verified observation seeded through `DeviceRegistry`; live admission is owned by the gateway runtime and existing engine tests. |
| Real reissue/rotate-key/rotate-server and Gateway stop through the real provider | Covered at the typed UI/runtime level with deterministic backends; real host-program operations remain blocked by the root/program condition above. |
| Manual visual/accessibility acceptance of the native window | **NOT CLAIMED**. Rune headless PNG/tree captures and the native release perf gate passed; no human visual sign-off was performed. |
| Signing/notarization/arm packaging and GA/default switch | Not in this task (MIN-23/MIN-38/D6); no release or tag was created. |
| MIN-36 engineering completion / merge to main | **DONE** at `814c5df` / merge `1d9dcb4`; no tag or Release was created. External root/host-program and physical-device gates above remain unclaimed. |
