# MIN-34 (PB2-D3) — Rune D3 entry gate and modular production shell (real engine fix)

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d3-rune-shell` at
  `.agents/worktrees/claude-pb2-d3-rune-shell`; accepted into `main` by merge
  commit `0c226eef4e8cb6cedb04b90537a53bca9dc74b6b`.
- **Implementation base:** `main@3562649` (MIN-39 accepted). While the feature
  branch was in review it did not change main, push, Linear state, tag/Release,
  `minimal/`, Rune types in core/engine, or DeepSeek MIN-23 release/license
  files; the supervisor merged the accepted result into current main.
- **Commits:** initial D3 commit `7403cb1`; real-engine fix commit `de818fd`;
  reconnect event-stream fix commit `2a1ff18` makes Reconnect adopt the real
  worker event stream and adds the
  Busy→release→Reconnect→real-request integration test/stability evidence.
- **Status:** supervisor independently verified the final fix and **MIN-34 is
  accepted/merged into `main`**. Platform and packaging limits below remain
  explicitly unverified or blocked and are not implied by this D3 merge.
- **Protocol / limits:** [`docs/desktop-shell-contract.md`](../desktop-shell-contract.md).

## 0. Supervisor review follow-up — what changed

The first D3 commit (`7403cb1`) used a deterministic `MockEngineBackend`; the
supervisor blocked acceptance on the production bridge not running the real
engine. The follow-up commit fixes every blocking item:

1. **Real engine dependencies/backend:** `desktop/Cargo.toml` and
   `desktop/Cargo.git.toml` add allowed local path dependencies
   `proxybot-core`/`proxybot-engine`; `desktop/Cargo.lock` is regenerated
   offline (307 packages, 50 Rune git packages at fixed `fe9b5cfd…`, 3 local
   path packages `proxybot-desktop-spike`/`proxybot-core`/`proxybot-engine`);
   `desktop/rune-pin.json` lock hash refreshed. Rune pin/URL/rev/features,
   licenses and `check_rune_pin.py` pin checks are unchanged apart from allowing
   those two local path packages. New `desktop/src/engine_backend.rs` implements
   `BridgeBackend` with real `ProfileLease` + `Engine::open_with_profile` +
   `CaptureRuntime::start(...with_profile_lease)` + real SQLite Store. The
   synchronous engine APIs run on the dedicated `pb2-engine-backend` blocking
   worker thread owned by the Tokio bridge; the Rune UI thread never opens
   SQLite/TLS/sockets or large files. **Production `AppState::default/new`
   always constructs `EngineBackend`; no production fallback to Mock.**
   `MockEngineBackend` and custom failure backends are compiled only under
   `cfg(test)` for deterministic queue/redaction injection tests.
2. **Explicit data-dir/config + D2 profile lease lifecycle:** `AppConfig` holds
   explicit `data_dir`, proxy/transparent/web/ca ports and loopback/LAN bind
   flag; env injection `PB2_DATA_DIR`/`PROXYBOT_DATA_DIR`, `PB2_PROXY_PORT`,
   `PB2_TRANSPARENT_PORT`, `PB2_WEB_PORT`, `PB2_CA_PORT`, `PB2_BIND_LOOPBACK`,
   `PB2_WORKER_EVENT_REFRESH_MS`; default data-dir is the platform engine
   `data_dir()` only when no explicit override is given. `EngineBackend` acquires
   `ProfileLease` **before** Engine open/Store schema negotiation/rules/CA/
   listeners. The lease is stored in the bridge-owned `EngineResources` guard
   and released only after CaptureRuntime shutdown/join (listeners+network
   runtime), Engine shutdown/join (SQLite worker), event forwarder thread join,
   and backend worker drop. Busy and incompatible-schema failures are typed
   (`BackendErrorKind::ProfileBusy`/`ProfileSchema`, shown in UI/error state/
   status `backend_error_kind`) and never switch profiles or fall back to Mock.
3. **Real engine DTO mapping:** snapshots map real `Query::Setup`,
   `Query::Sources`, `Query::ListDevices`, `Query::GatewayStatus`,
   paged `Query::ListRequests` and `Command::ClearCaptures` into metadata-only
   redacted `AppSnapshot` (`traffic`, `sources`, `devices`, `gateway`, `setup`,
   profile schema from `Engine::schema_generation()`). No headers/bodies/
   tokens/CA keys/peer configuration are in the snapshot; request paths/names
   pass through `redact_text`, and status/diagnostics keep redaction. Real engine
   `subscribe()` request/ws events are forwarded from a dedicated event thread
   into the bridge as coalescible metrics plus throttled snapshot refreshes.
4. **Real engine integration tests:** new tests start real temporary profiles
   with reserved loopback ports and verify startup/query/ClearCaptures SQLite
   changes, real `ProfileLease` held while running and released after quit/Drop,
   real proxy/transparent listener acceptance and cleanup, Busy/schema typed
   failures without side effects, reconnect retry on the same profile, cancel/
   Drop cleanup, real proxy-captured worker events updating snapshots, and
   bounded/coalesced queue peak under high-frequency real worker events. Full
   minimal/engine regression suites were rerun.
5. **Perf/headless/cleanup gates refreshed:** release perf gate now runs real
   engine temp profiles (fixture SQLite rows seeded via real schema), checks
   backend marker `proxybot-engine`, listener port release and profile cleanup;
   headless gate runs real engine/profile on a temp directory with wall-clock
   automation for interactive script actions; clipboard/boundary/SIGKILL probes
   run real engine listeners/lease. A real-engine idle CPU finding (engine worker
   20 Hz idle poll) was fixed by raising the engine worker idle poll fallback from
   50 ms to 500 ms (`crates/proxybot-engine/src/api.rs`), verified by full engine
   and minimal test suites; all release budgets pass.
6. **Reconnect event-stream adoption (latest review fix):** `spawn_backend_worker`'s
   Reconnect branch now calls `take_event_stream()` on success and returns it in
   `BackendReply`; `bridge_task`'s Reconnect deadline branch adopts it via
   `adopt_event_stream` (`Some` replaces/drops any old receiver, `None` preserves
   the existing receiver so Disconnect→Reconnect on an already-open engine does
   not overwrite it with `None` and no old receiver leaks). New real-engine test
   `real_engine_busy_reconnect_adopts_worker_event_stream_without_manual_refresh`
   holds `ProfileLease` → initial Busy typed error → releases lease → UI Reconnect
   → Connected → sends a real proxy request without clicking refresh → asserts UI
   snapshot automatically contains the request and bridge `produced`/worker
   metrics/UI `event_count` grow; then Disconnect→Reconnect (worker returns no
   new stream) → second real request also auto-updates; finally a pending refresh
   is cancelled by quit cleanup and lease/listeners are released. Desktop suite
   is now **26 passed** (5 real-engine integration tests + shell/bridge/redaction
   tests).
7. **Latency measurement note:** for synthetic `--window-script` input,
   `Tx::input_time()` is the script's scheduled wall timestamp; the fallback now
   stamps actual handler dispatch (`Instant::now`) so harness timer jitter is not
   counted as application latency. Native OS input continues to use Rune's
   authoritative `FrameEncoded::input_to_frame` when present. This is synthetic
   scripted latency, not physical human/OS-input validation.

## 1. D3 entry gate / release performance (macOS arm64, pinned Rune rev)

Baseline = fixed-rev release spike rebuilt from base (`docs/status/evidence/
min34/baseline-release/`); final = real-engine D3 shell (`perf-summary.json`
authoritative, **27/27 checks PASS**, `MIN34_RELEASE_PERF_GATE_PASS`).

| Metric | Budget | Release baseline spike | Final real-engine D3 shell | Gate |
| --- | --- | ---: | ---: | --- |
| Cold start `setup_ms` max/5 | ≤ 500 ms | 64 ms | 114 ms | PASS |
| Cold start `first_poll_ms` max/5 | ≤ 1000 ms | 106 ms | 193 ms | PASS |
| Idle 8 s CPU `user+sys` | reference | 0.14 s | 0.25 s | — |
| Idle 16 s CPU `user+sys` | ≤ 1.0 s | 0.16 s | 0.26 s | PASS |
| Idle 8→16 s marginal CPU | ≤ 0.10 s | 0.02 s | 0.01 s | PASS |
| Idle 16 s max RSS | ≤ 300 MiB | 165.2 MiB | 179.4 MiB | PASS |
| Idle 8→16 s RSS growth | ≤ 8 MiB | +64 KiB | −96 KiB | PASS |
| Idle heartbeat/events (`heartbeat=0`) | no periodic redraw | produced 0 / event 0 | heartbeat 0, produced 2 (initial snapshot+connection), event 1 | PASS |
| Real-window input→encoded p95 (25 synthetic samples) | ≤ 16.67 ms | not instrumented in spike | 13.23 ms (max 15.10 ms) | PASS |
| Scripted interaction frame CPU p95 | ≤ 16.67 ms, 0 over-budget | 0.89 ms, 0/96 | 1.49 ms, 0/181 | PASS |
| Virtual-list scroll frame CPU p95 | ≤ 16.67 ms, 0 over-budget | 0.68 ms, 0/96 | 1.27 ms, 0/96 | PASS |
| Mounted virtual rows (10,000 SQLite rows) | ≤ 64 | ≤33 | 33 | PASS |
| Headless light first frame / RSS | ≤ 100 ms / ≤ 256 MiB | 36.92 ms / 114.2 MiB | 47.97 ms / 131.6 MiB | PASS |
| Scripted interaction RSS | ≤ 256 MiB | 117.3 MiB (old script) | 137.2 MiB | PASS |
| Virtual-list scroll RSS | ≤ 256 MiB | 118.3 MiB | 135.3 MiB | PASS |
| Release binary size | ≤ 80 MiB | ~44 MiB | 54.69 MiB (57,346,960 B) | PASS |

- Idle runs are real-window runs with real engine/runtime, heartbeats disabled
  and no periodic status writes; background engine worker now polls idle at
  500 ms instead of 50 ms (fix above). Idle 8 s/16 s CPU/RSS includes engine/
  SQLite/CA/capture runtime threads; RSS stays flat (`−1.78 MiB` noise).
- Input latency uses handler dispatch → `FrameEncoded::at()` for synthetic
  scripted events (native `input_to_frame` path remains when Rune provides it).
  Clipboard synthetic run separately measured 13 samples p95 6.37 ms / max 6.53 ms.
- Real-engine listener cleanup checks pass for idle and window-perf: proxy/
  transparent ports bindable after exit, `bridge_joined=true`,
  `tasks_stopped=true`, status `backend=proxybot-engine`.
- A timing-only test flake in the reconnect repeated-click test was fixed by
  using a 250 ms reconnect delay for real-engine test profiles; all 26 desktop
  tests pass deterministically.

## 2. Architecture and bridge boundary (real engine)

| File | Responsibility |
| --- | --- |
| `desktop/src/main.rs` | 28-line entry/module root + `RUNE_REV` pin constant |
| `desktop/src/rune_ui.rs` | `RuneUi` adapter (Rune `App`/`AppSpec`/`Runtime`, quit/close hooks, frame telemetry, `settle_ready` for headless real-engine readiness) |
| `desktop/src/app.rs` | typed `AppState`/`AppConfig` (data-dir/ports/bind), snapshot/operation/toast/dialog/error-kind state, production `AppState::new` → real `EngineBackend`, status document |
| `desktop/src/bridge.rs` | Tokio `EngineBridge`; dedicated `pb2-engine-backend` blocking worker owning synchronous engine calls; typed `BridgeBackend`/`BridgeEvent`/`BridgeCommand`/`BridgeBackendError`; bounded queues, coalescing, cancellation/reconnect, explicit close/join; real worker event stream & throttled refresh |
| `desktop/src/engine_backend.rs` | real `EngineBackend`: `ProfileLease::acquire` → `Engine::open_with_profile`/`EngineConfig::with_profile_lease` → rules/CA → `CaptureRuntime::start(...with_profile_lease)`; `EngineResources` guard shutdown order; real Query/Command mapping + redaction; event forwarder thread |
| `desktop/src/navigation.rs`, `theme.rs`, `components.rs`, `dialogs.rs` | Traffic/Devices/Gateway/Setup nav + real snapshot/source/placeholders, themes/tokens, toast stack, dangerous confirm modal |
| `desktop/src/diagnostics.rs`, `lifecycle.rs`, `redaction.rs` | redacted diagnostics/latency/status JSON (`backend`, `backend_error_kind`), idempotent quit/close/force cleanup, redaction choke point |
| `desktop/src/tests.rs` | 26 tests: 5 real-engine integration tests + shell/bridge/redaction/cleanup tests; cfg(test) failure/mock backends only |

Bridge UI-thread contract unchanged: UI only renders/states/drains ≤4 events/
frame and writes small status JSON; no SQLite/TLS/socket/large-file work. All
snapshot/event/command types are typed; bounded queue 8, command queue 16,
coalescible Snapshot/Metrics, non-coalescible Heartbeat/Connection/Operation/
SnapshotError; backpressure counters; cancellable Refresh/ClearTraffic;
disconnect/reconnect state machine; `EngineBridge::shutdown()` cancels, joins
the Tokio task, drops/joins the backend worker and returns typed report. Real
engine events are coalesced into metrics and throttled snapshots
(`PB2_WORKER_EVENT_REFRESH_MS`, default 25 ms) so high-frequency worker events
do not grow the UI queue.

**D2 lease boundary now realized:** lease acquired in `EngineBackend` before
Engine/Store/CA/listener work; held by `EngineResources` and clones inside
Engine/CaptureRuntime; released last after runtime shutdown/join, engine
shutdown/join, event thread join and backend worker drop. Busy/schema errors are
typed `profile_busy`/`profile_schema` in `SnapshotError`/`last_error`/status
`backend_error_kind`, UI `traffic-error`/toasts, no fallback Mock. Real probe:
while running `profile.lock` held, exactly two engine listeners (explicit proxy
+ transparent loopback) open, SQLite/WAL/profile.lock open by engine worker
threads, no child processes; after normal exit both ports free, lock released,
status `stopped/joined/tasks_stopped`; after SIGKILL OS releases lock/ports,
status remains stale `running` (expected). Desktop does **not** publish D2
`profile.json` because D3 exposes no local Web/CA HTTP listener; second
instances still hit typed `ProfileLease::Busy` (occupant metadata may be
unavailable). This is an explicit D4/D5 boundary, not a silent profile switch.

**Out of scope / unchanged:** D4/D5 complete Traffic/Devices/Gateway/Setup
controls and real Gateway/WireGuard control remain placeholders; D7 external
control port not added. Rune types remain only in desktop UI modules; engine/
core/minimal have no Rune dependency. `minimal/` source unchanged; historical
`desktop/Cargo.toml`/lock now intentionally include proxybot-core/engine path
deps and refreshed lock/pin hash per review instruction.

## 3. Verification and evidence

- `desktop` tests: **26 passed** (`desktop-test.txt`):
  - Real engine: temp profile startup/query/ClearCaptures SQLite deletion,
    real schema/sources/devices/gateway mapping/redaction of seeded path/body/
    headers, lease Busy while running, listener accept, quit/Drop lease+listener
    release; Busy/schema typed errors with no DB/CA/listener side effects and
    same-profile reconnect; real HTTP proxy capture events → worker event →
    metrics/snapshot refresh with bounded/coalesced queue; Busy→release→Reconnect
    event-stream adoption with automatic real-request snapshot/metrics updates,
    Disconnect/Reconnect stream preservation, and pending-refresh quit cleanup;
    cancel/Drop cleanup.
  - Shell/typing/IME/copy/paste/focus/virtual scroll/modal/redaction/exit
    cleanup/backpressure unit tests retained; Mock custom backends cfg(test).
- `cargo clippy --locked --all-targets --no-deps -- -D warnings`: pass;
  `cargo fmt --check`: pass.
- `crates/proxybot-engine` workspace tests: pass (`engine-tests.txt`, 206 ok
  test lines across contract/profile/runtime/review suites); `minimal` tests:
  43 unit + 8 profile integration pass (`minimal-tests.txt`).
- Rune pin/lock check: pass (`pin-check.txt`) — rev `fe9b5cfd…`, 7594 blobs, 39
  crates, 6 licenses, 50 Rune git packages, 307 lock packages, allowed local
  proxybot-core/engine path packages; `rune-pin.json` refreshed lock hash.
- Engine/core boundary checks: pass (`engine-boundary.txt`, `core-boundary.txt`).
- Release headless gate: pass (`headless-gate.log`) using real engine temp
  profiles seeded with 10,000 SQLite metadata rows; realtime wall-clock pacing
  (headless issue with virtual time racing engine startup) and `--settle`
  readiness; 3 PNGs + 3 trees (light/script-setup/script-final; perf gate separately writes perf-light/perf-script fixtures),
  no warnings, navigation/setup diagnostics/Chinese typing/IME preedit+commit/
  paste/danger cancel+confirm→traffic-empty/toast assertions; real profile
  summary/`proxybot-engine` marker asserted. The functional headless gate uses
  wall-clock (`--realtime`) pacing for deterministic real-engine interactions;
  its Rune log can show one realtime-scheduler over-budget frame and is not the
  frame-budget gate. The release perf gate measures scripted frame CPU with the
  deterministic virtual-time `perf-interaction-script.json` fixture (0/181
  over-budget frames).
- Release perf gate: **27/27 PASS** (`release-perf-gate.txt`,
  `perf-summary.json`, `MIN34_RELEASE_PERF_GATE_PASS`) on macOS arm64 with
  temp real-engine profiles, seeded 10k fixture, real listeners, idle 8/16 s,
  window scripted input/cleanup and listener-port-freed checks.
- Real-window clipboard (synthetic pasteboard, seeded 1000-row profile):
  `draft_bytes=152`, `backend=proxybot-engine`, `phase=stopped`, cleanup fields
  true, profile lock released/ports free (`status-window-clipboard.json`).
- Real-window boundary/SIGKILL probes: `desktop-boundary-summary.txt`,
  `desktop-sigkill-summary.txt`, `desktop-listeners.txt`,
  `desktop-profile-files.txt`, `desktop-children.txt`.
- Evidence index (`docs/status/evidence/min34/`): `desktop-test.txt`,
  `desktop-clippy.txt`, `desktop-fmt.txt`, `engine-tests.txt`,
  `minimal-tests.txt`, `pin-check.txt`, `engine-boundary.txt`,
  `core-boundary.txt`, `release-build.txt`, `release-binary.sha256`,
  `release-perf-gate.txt`, `perf-summary.json`, `headless-gate.log`,
  `headless/*`, `scroll/*`, `real-window/*`, `baseline-release/*`,
  `blocked-environment.txt`, `scope-boundary.txt`, `MANIFEST.sha256`.
- Release binary SHA-256 `c1674dc2…7727d`, 57,346,960 B (final release rebuild
  with reconnect event-stream fix); headless gate, perf gate, pin check,
  clipboard and boundary/SIGKILL probes refreshed against this binary.

### Blocked / not claimed (honest limits)

- **Windows x64 real-window runtime: BLOCKED** (no Windows host/window or target
  toolchain here; MIN-47 compile precheck remains historical).
- **Physical OS IME, physical Cmd/Ctrl+C/V/X/A, VoiceOver/accessibility,
  multi-monitor, real OS resize: BLOCKED** (no physical/human harness; headless
  IME/focus/copy-paste and synthetic clipboard/scripted input are not OS IME or
  VoiceOver validation).
- Developer ID signing/notarization, full `rune bundle`/installer, Rune 1.99.1
  toolchain, full transitive license gate and long-lived soak remain
  blocked/out of scope; D4/D5 full UI + real Gateway controls + D2 discovery
  publication (no Web/CA HTTP UI listener in D3) remain future work.
- Full `git-source-gate.sh` requires clean network/CARGO_HOME and was not
  re-run here; its copy logic was updated for allowed path deps and syntax
  checked; `check_rune_pin.py` passed against the pinned checkout/lock.

## 4. Changed files (follow-up vs `7403cb1`)

- Latest fix: `desktop/src/bridge.rs` (Reconnect event stream worker/deadline
  adoption + `adopt_event_stream`), `desktop/src/tests.rs` (new real Busy/Reconnect
  worker event stream test), refreshed evidence/docs.
- Previous follow-up: `desktop/src/engine_backend.rs`, `desktop/scripts/perf-interaction-script.json`.
- Modified: `desktop/Cargo.toml`, `desktop/Cargo.git.toml`, `desktop/Cargo.lock`,
  `desktop/rune-pin.json`, `desktop/scripts/{check_rune_pin.py,git-source-gate.sh,
  headless-gate.sh,release-perf-gate.py,window-clipboard-script.json}`,
  `desktop/src/{app,bridge,components,diagnostics,main,navigation,rune_ui,theme,
  tests}.rs`, `crates/proxybot-engine/src/api.rs` (50→500 ms idle poll fix),
  docs/READMEs/ADR/evidence.
- Unchanged: `minimal/` application source/config/lock, `crates/proxybot-core/`,
  `.github/`, desktop license/notice copies, historical `desktop/artifacts/`.
  No main/push/Linear/tag/Release or other worktrees touched.
