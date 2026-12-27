# PB2-D3 / MIN-34 — Rune desktop shell contract, bridge boundary and limits

This document describes the production shell implemented under `desktop/` for the
pinned Rune revision `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`, with the
supervisor-review follow-up real-engine integration. It is the protocol/limits
reference for the `RuneUi` adapter, real `EngineBackend`, typed Tokio bridge,
redaction boundary, headless automation and D3 release budgets. D4/D5 full
feature UI and real Gateway controls remain out of scope; `minimal/` is unchanged.

## 1. Module boundaries and dependencies

| Module | Responsibility | Rune types? |
| --- | --- | --- |
| `desktop/src/main.rs` | Entry point, module wiring, `RUNE_REV` pin constant. | No |
| `desktop/src/rune_ui.rs` | `RuneUi` adapter: `App`/`AppSpec`/`Runtime`, event-loop hooks (`setup`/`poll`/`on_key`/`on_quit`/`on_close`), `settle_ready` headless readiness, frame-encoded telemetry wiring. | Yes (boundary owner) |
| `desktop/src/app.rs` | Typed `AppState`, explicit `AppConfig` (data-dir/ports/bind/env injection), snapshot/operation/error-kind/toast/dialog state, interactions, status assembly; production `AppState::default/new` **always** constructs real `EngineBackend`. | Only `TextEdit` for draft |
| `desktop/src/bridge.rs` | Tokio `EngineBridge`; dedicated `pb2-engine-backend` blocking worker; typed `BridgeBackend`/`BridgeCommand`/`BridgeEvent`/`BridgeBackendError`/`AppSnapshot`; bounded/coalescing queues, backpressure metrics, cancellation, reconnect, explicit close/join, worker event stream & throttled refresh. | No |
| `desktop/src/engine_backend.rs` | Real `EngineBackend`: `ProfileLease::acquire` → `Engine::open_with_profile`/`EngineConfig::with_profile_lease` → rules/CA → `CaptureRuntime::start(...with_profile_lease)`; bridge-owned `EngineResources` shutdown guard; real `Setup`/`Sources`/`ListDevices`/`ListRequests`/`GatewayStatus`/`ClearCaptures` mapping/redaction; event forwarder thread. | No |
| `desktop/src/navigation.rs` | `NavRoute` (Traffic/Devices/Gateway/Setup) keys/labels/source placeholders. | No |
| `desktop/src/theme.rs` | Appearance mode and semantic `Tokens` (colors, spacing, radii, typography). | Rune `Color`/`TextStyle` |
| `desktop/src/components.rs` | Header, sidebar/nav, bridge toolbar, real snapshot/placeholder pages, sources/devices/gateway/setup cards, 10k virtual rows, draft/IME/copy-paste/diagnostics card. | Rune view DSL |
| `desktop/src/dialogs.rs` | Toast stack and dangerous confirmation modal. | Rune view DSL |
| `desktop/src/diagnostics.rs` | Redacted diagnostic log, bounded latency telemetry, `StatusDocument` (`backend`, `backend_error_kind`, bridge/cleanup/telemetry) atomic writer. | No |
| `desktop/src/lifecycle.rs` | Startup/poll/key shortcuts, auto-exit wake, idempotent quit/close cleanup, forced cleanup + bridge shutdown/join. | `Waker`/`Tx` hooks |
| `desktop/src/redaction.rs` | `RedactedText`/`redact_text` secret-pattern choke point. | No |

`desktop/Cargo.toml` + `desktop/Cargo.git.toml` now include the allowed local
path dependencies `proxybot-core = "../crates/proxybot-core"` and
`proxybot-engine = "../crates/proxybot-engine"`; `desktop/Cargo.lock` is
refreshed offline (307 packages, 50 Rune git packages at the fixed rev, 3 local
path packages). Rune pin URL/rev/features, license copies and `minimal/` are
unchanged. `check_rune_pin.py` explicitly allows only those path packages and
verifies the Rune git closure; `rune-pin.json` lock hash was refreshed. Rune
types stay in the desktop UI modules; core/engine/minimal have no Rune
dependency. `MockEngineBackend` and custom failure backends are `cfg(test)`
only; production never falls back to them.

## 2. UI thread vs Tokio bridge (real engine)

**UI thread (`RuneUi`/`view`/`poll`):** renders `AppState`, handles pointer/key/
clipboard/IME input, drains ≤4 bridge events/frame, and writes the small atomic
status file. It never opens SQLite, does TLS/socket I/O, creates listeners,
reads large files, or calls synchronous engine APIs.

**Bridge background:** `EngineBridge` owns a one-worker Tokio runtime
(`pb2-tokio-bridge`) for timers/cancellation/commands and spawns a dedicated
blocking `pb2-engine-backend` worker thread that owns `EngineBackend` and calls
synchronous `ProfileLease`/`Engine`/`CaptureRuntime` APIs. Real engine worker
events arrive from a `pb2-engine-events` forwarder thread through a bounded
channel (64) and are coalesced/throttled into bridge metrics + snapshot refresh
(`PB2_WORKER_EVENT_REFRESH_MS`, default 25 ms).

### 2.1 Typed snapshot, events and errors

`AppSnapshot` is metadata-only (no request/response bodies, headers, tokens, CA
keys or peer config):

```text
AppSnapshot {
  revision, captured_at_ms, profile { label, ownership, schema generation/min_reader/max_writer },
  traffic[TrafficRow], sources[SourceRow], devices[DeviceSummary],
  gateway GatewaySummary, setup SetupSummary, capabilities[]
}
TrafficRow { id, method, host, path, status, duration_ms, source }
SourceRow { client_ip, source_type, identity_source, confidence, device_id, count, last_ts_ms }
```

Real mapping: `Query::ListRequests` paged (1,000/page) up to configured
`traffic_rows`; `Query::Sources`; `Query::ListDevices` (id/display_name/
transport/status/confidence only; keys/notes omitted); `Query::GatewayStatus`
state/transport/online peer count/redacted source/health/error detail (no peer
identity/key data); `Query::Setup` platform/ports/lan hint; profile schema from
`Engine::schema_generation()`. Arbitrary strings/paths pass `redact_text` at
the mapping boundary. `Command::ClearCaptures` clears the real SQLite store and
returns a fresh snapshot.

`BridgeEvent` variants: `Snapshot(Box<AppSnapshot>)` (coalescible),
`SnapshotError { kind: BackendErrorKind, message: RedactedText }`,
`Metrics(BridgeMetrics)` (coalescible), `Heartbeat { seq }` (disabled with
`PB2_SPIKE_HEARTBEAT_MS=0`), `Connection { state, reason }`, and
`Operation { id, kind, outcome }` (`Completed`/`Cancelled`/`Failed`/
`Rejected`). `BackendErrorKind` labels include `profile_busy`,
`profile_schema`, `profile_error`, `runtime_error`, `storage_error`,
`backend_error`; typed kind is exposed in UI state and status JSON
`backend_error_kind`.

`BridgeBackend` trait:

```rust
pub trait BridgeBackend: Send + 'static {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError>;
    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError>;
    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError>;
    fn reconnect_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> { ... }
    fn take_event_stream(&mut self) -> Option<mpsc::Receiver<BridgeBackendEvent>> { None }
    fn shutdown(&mut self) {}
}
```

### 2.2 Queues, coalescing, cancellation, reconnect and close/join

- Event queue capacity default 8; UI drain batch 4; command queue capacity 16
  (`try_send` non-blocking typed `BridgeSubmitError`: QueueFull/Closing/Closed/
  NotConnected/AlreadyDisconnected/AlreadyConnected/AlreadyReconnecting/
  OperationInProgress/NoOperationInProgress/BackendUnavailable).
- `Snapshot`/`Metrics` replace an existing queued slot of the same class
  (`coalesced` counter); non-coalescible events append until capacity and
  overflow increments `dropped_full`; `peak_queue`/`queue_len`/`produced`/
  `received`/`enqueued` and command/operation/reconnect/task counters are
  exposed in `BridgeStatsSnapshot`, UI status and tests. Real event bursts use
  the same bounded queue and coalescible metrics.
- Refresh/ClearTraffic accepted only when Connected and no operation pending;
  duplicate clicks rejected typed before enqueue. CancelOperation cancels a
  pending operation with typed `Cancelled`; no pending returns
  `NoOperationInProgress`. Disconnect cancels pending, transitions
  Disconnected and rejects commands typed; repeated disconnect rejected.
  Reconnect accepted only from Disconnected, transitions Reconnecting →
  Connected+snapshot or Disconnected+redacted reason; repeated reconnect typed
  rejection. For real backend, reconnect retries the identical injected profile
  (Busy/schema failures may resolve; never switches profile or mock). On
  successful Reconnect the backend worker also calls `take_event_stream()` and
  returns any new receiver; `bridge_task` adopts it via `adopt_event_stream`
  (`Some` replaces/drops any old receiver safely, `None` preserves the existing
  receiver so Disconnect→Reconnect on the same open engine does not lose the
  stream). The Busy→release→Reconnect→real proxy request test verifies automatic
  metrics/throttled snapshot refresh without manual refresh.
- `EngineBridge::shutdown()` is idempotent: state Closing, cancel signal, bounded
  join of Tokio task (2 s, abort fallback), drops runtime, closes queue, returns
  `BridgeShutdownReport`. Bridge task drops event receiver, sends `Shutdown` to
  backend worker and awaits backend cleanup + joins worker thread before marking
  `tasks_stopped`. `App::on_quit`/`on_close` use idempotent
  `lifecycle::quit_cleanup`; `AppState` Drop repeats cleanup.

### 2.3 D2 profile lease and real engine resources

`EngineBackend::open_now`/initial snapshot on the backend worker thread:

1. `ProfileLease::acquire(data_dir)` **before** any Engine/Store/rules/CA/
   listener work; Busy/unsafe/profile errors map to typed `ProfileBusy`/
   `Profile` without creating DB/CA/listeners.
2. `Engine::open_with_profile(history.sqlite, EngineConfig::new(...)
   .with_profile_lease(...).with_setup(...).with_gateway_status(...), lease)` —
   schema negotiation/migration happens before rules/CA/listeners; schema
   errors map typed `ProfileSchema` with no writes.
3. Rules/passthrough files inside leased data-dir; engine `subscribe()` event
   forwarder thread (bounded 64 channel).
4. `CaptureRuntime::start(RuntimeConfig::new(proxy_listen, transparent_listen,
   explicit_proxy, data_dir, engine_sink, engine_control, rules, passthrough,
   NoHandoff).with_profile_lease(lease).with_join_timeout(...))` binds real
   explicit-proxy + transparent listeners and CA in the leased profile.
5. `EngineResources` owns `lease`, `engine`, `runtime`, event thread/receiver.
   Shutdown order: CaptureRuntime `shutdown`/drop (joins network tasks/supervisor
   and stops engine), explicit Engine `shutdown()`/`join()`/drop, drop event
   receiver + join event thread, then **lease drop last**. Failure at any open
   step calls the same shutdown before returning typed error.
6. UI never holds/opens the profile. Busy/schema errors show typed UI
   `traffic-error`, toast and `backend_error_kind`; no fallback. Tests assert
   lease Busy while running, release after quit/Drop, ports free after cleanup,
   real DB rows change on ClearCaptures, and real proxy listener cleanup.
   Desktop does not publish D2 `profile.json` discovery because D3 has no Web/CA
   HTTP UI listener; second instances still receive typed Busy (occupant metadata
   may be unavailable).

## 3. Redaction boundary

`RedactedText::new(raw)` is the only constructor for arbitrary diagnostic
strings; `redact_text` handles PEM private-key blocks, Authorization/Proxy-
Authorization/Cookie/Set-Cookie/API-key/token/secret/password/client-secret
fields, bearer/credential prefixes (`sk-`, `ghp_`, `github_pat_`, `xoxb-`,
`xoxp-`, `AKIA`), WireGuard peer config (`[Peer]`/`[Interface]`, PrivateKey/
PresharedKey/PublicKey/Endpoint/AllowedIPs), and body/req_body/resp_body fields.
All diagnostics/errors/crash notes/toasts/status strings and copied diagnostics
pass through it; bridge errors/connection reasons/operation failures are
redacted; request paths/names from the engine are redacted before snapshot;
status contains `draft_bytes` only (never draft/body text). Snapshot DTOs omit
headers/bodies/tokens/CA keys/peer config; device public keys/notes omitted.
Tests inject secrets through failure backends, crash notes, draft and seeded
real DB path/header/body and verify no leak in diagnostics copy/status/toasts/
rendered tree (draft itself is intentionally user-editable display).

## 4. UI shell contract (real data, D4/D5 placeholders)

- Navigation Traffic/Devices/Gateway/Setup (`nav-*`, selected state, Cmd/Ctrl+
  1..4, `navigate_count`), typed rejection while closing.
- Theme tokens/light/dark toggle; loading/ready/empty/error banners
  (`traffic-loading`, `traffic-ready`, `traffic-empty`, `traffic-error`,
  devices equivalents); inline toolbar/sidebar status; max-8 toast stack with
  dismiss keys; dangerous clear confirmation modal (`confirm-modal`,
  `confirm-cancel`, `confirm-confirm`, scrim, Escape) backed by real
  `ClearCaptures`; type rejection for repeated/while-closing/disconnected
  actions.
- Traffic shows real Engine metadata rows via `virtual_rows` (10k fixture rows,
  33 mounted while scrolling) and Chinese draft/IME/copy/paste self-test.
  Devices shows redacted `SourceRow`/`DeviceSummary` cards from real queries.
  Gateway shows real `GatewayStatus` state/transport/online-peer count/detail
  placeholder (control remains D4/D5). Setup shows real profile schema/label,
  ports (Web/CA marked 未监听 when 0), capabilities, lease ownership text and
  redacted diagnostics copy. D4/D5 full feature UI remains out of scope.
- Bridge toolbar shows connection/operation/placeholder summary; buttons call
  typed bridge commands; status JSON adds `backend:"proxybot-engine"` and
  `backend_error_kind`.

## 5. Automation, evidence and budgets

- Headless gate (`headless-gate.sh`) now bootstraps a temporary real profile,
  seeds 10,000 metadata rows in real SQLite engine schema, runs release binary
  with realtime wall-clock pacing (`--realtime` + `--settle` readiness), and
  asserts 3 PNG/3 trees (light/script-setup/script-final), no warnings, keys, real profile summary/`proxybot-
  engine` marker, Chinese typing, IME preedit+commit, paste, nav/setup
  diagnostics, danger cancel/confirm → `traffic-empty`, toast stack, row-0 gone,
  valid PNGs.
- Release perf gate (`release-perf-gate.py`) uses temporary real profiles for
  every run (real lease/CA/SQLite/listeners), seeds 10k metadata rows via real
  engine schema for headless light/scroll, uses deterministic
  `perf-interaction-script.json` for headless scripted frame/RSS metrics, runs
  5 fresh-profile real-window cold starts, idle 8 s/16 s, window-perf scripted
  input/cleanup and asserts backend marker + listener ports freed. 27/27 checks
  pass.
- Real-window clipboard script uses seeded temp profile; synthetic host
  clipboard 76→152 draft bytes with real engine cleanup verified; not physical
  Cmd+C/V or OS IME.
- Boundary/SIGKILL probes on release binary verify real engine holds
  `profile.lock`, opens only explicit-proxy/transparent listeners, closes ports/
  releases lock after normal exit and OS releases both after SIGKILL.

### D3 release budgets and final results (macOS arm64, pinned Rune rev)

Baseline = fixed-rev release spike rebuilt and retained under
`docs/status/evidence/min34/baseline-release/`; final = real-engine shell.
`perf-summary.json` is authoritative (27 checks PASS).

| Metric | Budget | Release baseline spike | Final real-engine shell | Result |
| --- | --- | ---: | ---: | --- |
| Cold start `setup_ms` max/5 | ≤ 500 ms | 64 ms | 114 ms | PASS |
| Cold start `first_poll_ms` max/5 | ≤ 1000 ms | 106 ms | 193 ms | PASS |
| Idle 8 s CPU | reference | 0.14 s | 0.25 s | — |
| Idle 16 s CPU | ≤ 1.0 s | 0.16 s | 0.26 s | PASS |
| Idle 8→16 s marginal CPU | ≤ 0.10 s | 0.02 s | 0.01 s | PASS |
| Idle 16 s RSS | ≤ 300 MiB | 165.2 MiB | 179.4 MiB | PASS |
| Idle RSS growth | ≤ 8 MiB | +64 KiB | −96 KiB | PASS |
| Idle heartbeat/events | heartbeat off; no periodic redraw | produced 0 / event 0 | produced 2 / event 1 | PASS |
| Input→encoded p95 (25 synthetic samples) | ≤ 16.67 ms | not instrumented | 13.23 ms p95 / 15.10 ms max | PASS |
| Scripted interaction frame CPU p95 | ≤ 16.67 ms, 0 over | 0.89 ms, 0/96 | 1.49 ms, 0/181 | PASS |
| Virtual-list scroll frame CPU p95 | ≤ 16.67 ms, 0 over | 0.68 ms, 0/96 | 1.27 ms, 0/96 | PASS |
| Virtual rows mounted (10k) | ≤ 64 | ≤33 | 33 | PASS |
| Headless light first frame | ≤ 100 ms | 36.92 ms | 47.97 ms | PASS |
| Headless light RSS | ≤ 256 MiB | 114.2 MiB | 131.6 MiB | PASS |
| Scroll RSS | ≤ 256 MiB | 118.3 MiB | 135.3 MiB | PASS |
| Scripted RSS | ≤ 256 MiB | 117.3 MiB | 137.2 MiB | PASS |
| Release binary | ≤ 80 MiB | ~44 MiB | 54.69 MiB | PASS |

Engine worker idle poll was 50 ms (20 Hz) in the first real-engine run and
pushed idle marginal CPU to 0.16 s; it was raised to 500 ms with fallback wake
semantics documented and verified by engine (206 test lines) and minimal (43+8)
suites. Input latency for synthetic script uses handler dispatch time (script
scheduled timestamp would include harness timer jitter); native OS input uses
Rune `FrameEncoded::input_to_frame` when present. Scripted input is synthetic,
not physical human/OS-input validation.

## 6. Explicit limits / blocked gates

- **Windows x64 real-window runtime: BLOCKED** (no Windows host/window/toolchain
  here); MIN-47 compile precheck remains historical.
- **Physical OS IME (Pinyin/Japanese/Windows), physical Cmd/Ctrl+C/V/X/A,
  drag/selection, VoiceOver/accessibility, multi-monitor, real OS resize:
  BLOCKED** — synthetic headless IME/focus/clipboard and scripted input only.
- Developer ID signing/notarization, full `rune bundle`/installer, pinned Rune
  1.99.1 toolchain, full transitive license gate and long-lived soak remain
  blocked/out of scope.
- D4/D5 complete UI and real Gateway/WireGuard control remain placeholders; D7
  external control port not added. Desktop does not publish D2 `profile.json`
  discovery (no Web/CA HTTP UI listener in D3); lease Busy is still enforced.
- Full network-isolated `git-source-gate.sh` rerun was not performed here; its
  copy logic was updated for allowed path deps and syntax checked;
  `check_rune_pin.py` passes against the pinned checkout/lock.
