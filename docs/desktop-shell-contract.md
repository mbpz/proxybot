# PB2-D3 / MIN-34 — Rune desktop shell contract, bridge boundary and limits

This document describes the production-shell contract implemented under `desktop/`
for the pinned Rune revision `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`. It is the
protocol/limits reference for the `RuneUi` adapter, typed Tokio bridge, redaction
boundary, headless automation and D3 performance budgets. It does not replace
ADR-0019; the desktop shell remains isolated from shipping `minimal/` and is not a
published product release in this issue.

## 1. Module boundaries

| Module | Responsibility | Rune types? |
| --- | --- | --- |
| `desktop/src/main.rs` | Process entry point, module wiring, `RUNE_REV` pin constant. | No |
| `desktop/src/rune_ui.rs` | `RuneUi` adapter: owns `App`/`AppSpec`/`Runtime`, event-loop hooks (`setup`/`poll`/`on_key`/`on_quit`/`on_close`), headless runtime construction and frame-encoded telemetry wiring. | Yes (boundary owner) |
| `desktop/src/app.rs` | Typed `AppState`, `AppConfig`, snapshots-state, operation state, toasts/dialogs state, navigation/theme/quit/bridge interaction methods, status document assembly. | Only `TextEdit` for the draft field |
| `desktop/src/bridge.rs` | `EngineBridge` on a dedicated Tokio runtime, bounded/coalescing event queue, bounded command queue, typed `BridgeBackend`/`BridgeCommand`/`BridgeEvent`/`AppSnapshot`, cancellation, reconnect, explicit close/join, metrics. | No |
| `desktop/src/navigation.rs` | `NavRoute` contract (Traffic/Devices/Gateway/Setup), keys/labels/placeholder metadata. | No |
| `desktop/src/theme.rs` | Appearance mode and semantic `Tokens` (colors, spacing, radii, typography); only place raw colors are constructed. | Rune `Color`/`TextStyle` values |
| `desktop/src/components.rs` | View composition: header, sidebar/navigation, bridge toolbar, Traffic/Devices/Gateway/Setup placeholders, virtual rows, input/IME/diagnostics card. | Rune view DSL |
| `desktop/src/dialogs.rs` | Toast stack and dangerous-action confirmation modal. | Rune view DSL |
| `desktop/src/diagnostics.rs` | Redacted diagnostic event log, bounded latency telemetry, `StatusDocument` and atomic status-file writer. | No |
| `desktop/src/lifecycle.rs` | Startup/auto-exit wake, UI-thread poll, key shortcuts, idempotent quit/close cleanup, explicit bridge shutdown/join. | `Waker`/`Tx` hooks |
| `desktop/src/redaction.rs` | `RedactedText` and secret-pattern redaction choke point. | No |

`proxybot-core`, `proxybot-engine` and `minimal/` have no Rune dependency; the
desktop crate does not add any path dependency to them in D3 (the fixed
`desktop/Cargo.toml` + `desktop/Cargo.lock` remain unchanged, verified by
`desktop/scripts/check_rune_pin.py`). A future real-engine adapter must stay in
`desktop/` and cross the `BridgeBackend` contract below; Rune types cannot move into
core/engine.

## 2. UI thread vs Tokio bridge

**UI thread (`RuneUi` / `view` / `poll`):** renders `AppState`, handles pointer/key/
clipboard/IME events, drains a bounded number of bridge events per frame, and writes
the small atomic status file for evidence. It never opens SQLite, performs TLS or
socket I/O, creates listeners, reads large files, or runs the engine.

**Background Tokio runtime (`EngineBridge`):** a dedicated one-worker Tokio runtime
owns a single supervised task (`pb2-tokio-bridge`) and the injected
`BridgeBackend`. All snapshot generation, operation delays, cancellation timers,
reconnect timers and optional heartbeat ticks run there.

### 2.1 Typed snapshot and events

`AppSnapshot` is metadata-only and intentionally has no request/response bodies,
headers, tokens, CA keys or peer configuration fields:

```text
AppSnapshot {
  revision, captured_at_ms, profile { label, ownership, schema_generation,
      schema_min_reader, schema_max_writer }, traffic[TrafficRow],
  devices[DeviceSummary], gateway { state, transport, active_peers, detail },
  setup { platform, ports, lan_hint }, capabilities[]
}
TrafficRow { id, method, host, path, status, duration_ms, source }
```

`BridgeEvent` variants:

- `Snapshot(Box<AppSnapshot>)` — coalescible (latest snapshot replaces an older queued
  snapshot);
- `SnapshotError { message: RedactedText }` — typed initial-load error state;
- `Metrics(BridgeMetrics)` — coalescible high-frequency metric event;
- `Heartbeat { seq }` — non-coalescible optional heartbeat (disabled by
  `PB2_SPIKE_HEARTBEAT_MS=0` for genuine idle);
- `Connection { state, reason: Option<RedactedText> }` — typed connection/state
  transitions (`Connecting`, `Connected`, `Disconnected`, `Reconnecting`, `Closing`,
  `Closed`);
- `Operation { id, kind, outcome }` — typed operation outcome
  (`Completed`, `Cancelled`, `Failed`, `Rejected`) for `Refresh`, `ClearTraffic` or
  `Reconnect`.

`BridgeBackend` is the replaceable engine-facing contract:

```rust
pub trait BridgeBackend: Send + 'static {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, String>;
    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, String>;
    fn clear_traffic(&mut self) -> Result<AppSnapshot, String>;
    fn reconnect_snapshot(&mut self) -> Result<AppSnapshot, String> { ... }
}
```

D3 ships `MockEngineBackend` (deterministic 10,000-row metadata placeholder,
devices/gateway/setup summaries, configurable failure injection, drop marker) for
D4/D5 placeholder UI and automation. D4/D5 can provide a real `proxybot-engine`
adapter without changing the UI state/event/queue contracts.

### 2.2 Bounded queues, coalescing, throttling and backpressure

- Event queue capacity defaults to `BRIDGE_CAPACITY = 8` (`BridgeConfig::event_capacity`).
- UI poll drains at most `BRIDGE_POLL_BATCH = 4` events per frame
  (`BridgeConfig::poll_batch`).
- Command queue capacity defaults to `BRIDGE_COMMAND_CAPACITY = 16`; UI `submit`
  uses non-blocking `try_send` and returns typed `BridgeSubmitError`:
  `QueueFull { capacity }`, `Closing`, `Closed`, `NotConnected { state }`,
  `AlreadyDisconnected`, `AlreadyConnected`, `AlreadyReconnecting`,
  `OperationInProgress { kind }`, `NoOperationInProgress`, `BackendUnavailable`.
- Coalescible events (`Snapshot`, `Metrics`) replace an existing queued event of the
  same class; replacement increments `coalesced` and never grows the queue.
- Non-coalescible events append while `len < capacity`; overflow increments
  `dropped_full` and is surfaced through metrics. Heartbeats are emitted on a fixed
  Tokio interval and can be disabled (`heartbeat_ms = 0`, no timer at all) for idle.
- `BridgeCounters`/`BridgeStatsSnapshot` expose `produced`, `coalesced`,
  `dropped_full`, `received`, `enqueued`, `queue_len`, `peak_queue`,
  `commands_submitted/accepted/rejected`, `operations_started/completed/failed/
  cancelled/rejected`, `reconnects`, `tasks_started/stopped`, and bridge closed state.
  Both Rust tests and the status document expose these counters; high-frequency
  tests push 5,000/10,000 coalescible events and assert `peak_queue <= capacity`.

### 2.3 Operations, cancellation, disconnect/reconnect and close/join

- `Refresh` and `ClearTraffic` are admitted only while `Connected` and not already
  pending; duplicate UI clicks fail with typed `OperationInProgress` (or
  `BridgeSubmitError::OperationInProgress`) without enqueueing a second command.
- Operations run with a configurable deadline (`PB2_BRIDGE_REFRESH_DELAY_MS`,
  `PB2_BRIDGE_RECONNECT_DELAY_MS`; defaults 90 ms/140 ms). `CancelOperation` cancels
  the pending operation and emits typed `OperationOutcome::Cancelled` (no completion
  snapshot for a cancelled operation). With no pending operation it returns typed
  `NoOperationInProgress`.
- `Disconnect` cancels any pending operation, transitions to `Disconnected`, and
  emits typed `Connection` with a redacted reason; commands other than `Reconnect`
  are rejected with typed `NotConnected { state }`. Repeated disconnect returns
  `AlreadyDisconnected`.
- `Reconnect` is accepted only from `Disconnected`; it reserves a pending operation,
  transitions to `Reconnecting`, runs the backend reconnect on Tokio, and on success
  transitions `Connected` with a fresh snapshot and typed operation completion; on
  failure it transitions `Disconnected` with a redacted reason and typed failure.
  Repeated reconnects return `AlreadyReconnecting`/`OperationInProgress`.
- **Explicit close/join:** `EngineBridge::shutdown()` is idempotent, transitions to
  `Closing`, signals cancellation, waits up to 2 seconds for the Tokio task, aborts
  only on timeout, drops the Tokio runtime, marks the queue closed and returns
  `BridgeShutdownReport { joined, tasks_stopped, bridge_closed, state, pending_cancelled }`.
  `Drop for EngineBridge` and `Drop for AppState` use the same path. `App::on_quit`
  and `App::on_close` call the idempotent `lifecycle::quit_cleanup`, which cancels/
  joins through the UI path and writes final status (`quit_cleanup_count = 1`).
  `AppState::Drop` cancels an in-flight operation as `Cancelled` and records the
  final state; repeated cleanup is a no-op.

### 2.4 D2 profile lease boundary and cleanup guarantees

The D3 desktop shell is **not** a profile owner and never opens the Lite SQLite
database, CA, handoff key or listeners from the UI thread. Its UI thread has no
synchronous DB/TLS/socket/large-file work; the bridge backend is the only place a
future engine adapter would touch engine resources.

When D4/D5 wire a real `proxybot-engine` backend:

1. acquire `ProfileLease` before starting the bridge/runtime (never inside the UI
   thread or after binding/CA/SQLite work);
2. retain the lease in a bridge-owned resource guard that drops only after
   `EngineBridge::shutdown()` has joined the Tokio task and torn down listeners;
3. publish/update discovery metadata through the engine/profile layer, not from
   desktop UI code;
4. keep all requests/responses typed and redacted; never expose profile paths,
   keys, tokens or peer configuration in diagnostics.

D3 verifies the equivalent ownership order with a backend drop marker, bounded
queue closure and task-stopped/joined assertions: force cleanup and Drop both stop
the task, close the queue and drop the backend; the scripted real-window quit path
prints `phase="stopped"`, `tasks_started=1`, `tasks_stopped=true`,
`bridge_closed=true`, `bridge_running=false`, `bridge_joined=true`,
`quit_cleanup_count=1`. A shell-level real-window probe confirms no listening TCP
sockets or profile files are opened by the shell (see status report evidence).

## 3. Redaction boundary

`RedactedText::new(raw)` is the only constructor for arbitrary diagnostic strings;
`Display`/`Debug` expose only redacted content. `redact_text` handles:

- PEM private-key blocks (`-----BEGIN ... PRIVATE KEY-----` … `-----END ...`);
- `Authorization`/`Proxy-Authorization`/`Cookie`/`Set-Cookie`/API-key/token/secret/
  password/client-secret fields (case-insensitive, field-shaped boundaries,
  preserving non-sensitive prefixes);
- bearer tokens and common credential prefixes (`sk-`, `ghp_`, `github_pat_`,
  `xoxb-`, `xoxp-`, `AKIA`);
- WireGuard peer configuration (`[Peer]`/`[Interface]`, `PrivateKey`,
  `PresharedKey`, `PublicKey`, `Endpoint`, `AllowedIPs`);
- body fields (`body`, `req_body`, `resp_body`).

What is protected: `DiagnosticsState` events/errors/crash notes, toast messages,
`last_event`/`last_error`/`last_rejection`, operation error messages from bridge
backends, bridge connection reasons, diagnostics copy text, and every string field
in the status JSON. The status file contains `draft_bytes` only—never draft/body
text—and omits `draft_text`. Snapshot DTOs have no body/header/secret fields by
construction. Crashing/error paths are represented only through `record_crash`
(redacted) and redacted operation failures; secret injection tests assert the
secrets never appear in diagnostic copy, status, toasts, diagnostics summary, or
the rendered UI tree (the editable draft itself is intentionally displayed to its
user, not logged).

## 4. UI shell contract (D3 placeholder scope)

- **Navigation:** Traffic, Devices, Gateway, Setup (`nav-traffic`, `nav-devices`,
  `nav-gateway`, `nav-setup`); selected state; `page-title` changes; Cmd/Ctrl+1..4
  keyboard shortcuts; `navigate_count` tracks transitions; navigation while
  closing is rejected and typed.
- **Theme/tokens:** light/dark semantic tokens and `theme-toggle`; mode toggle is
  rejected typed while closing.
- **Loading/empty/error:** `traffic-loading`, `traffic-ready`, `traffic-empty`,
  `traffic-error` (and Devices equivalents) with redacted error text; bridge
  toolbar shows connection/operation summary.
- **Toasts/inline errors:** bounded toast stack (max 8) with kind labels, dismiss
  keys `toast-dismiss-{id}` and redacted messages; inline toolbar/sidebar status
  and error states; no secrets.
- **Dangerous confirmation modal:** `danger-clear-button` opens `confirm-modal`
  (`role="dialog"`, title/detail, `confirm-cancel`, `confirm-confirm`); Escape or
  cancel closes; confirm submits `ClearTraffic` operation; opening while
  disconnected/closing is typed rejection.
- **Placeholders:** Traffic includes a 10,000-row metadata `virtual_rows` list and a
  multiline Chinese draft/copy/paste self-test; Devices shows redacted device
  summaries; Gateway shows typed gateway state/detail placeholder; Setup shows
  profile/schema/port/capability summary and redacted diagnostics with copy button.
  D4/D5 full Traffic/Devices/Gateway/Setup controls are intentionally not
  implemented here; the shell leaves their contracts and placeholders.
- **Actions while closing:** `navigate_to`, `toggle_theme`, refresh/clear/disconnect/
  reconnect/confirm/copy actions return typed rejection, set `last_rejection`, emit
  a warning toast/diagnostic and `last_event` containing `关闭中` rather than
  silently mutating state. Repeated quit clicks are ignored with a warning toast.

## 5. Automation and evidence contracts

- Headless CLI (`--snap`, `--tree`, `--script`) through Rune's pinned headless
  runtime; deterministic PNG/tree artifacts under
  `docs/status/evidence/min34/headless/`.
- Updated `desktop/scripts/headless-script.json` covers keyboard focus, Chinese
  typing, IME preedit + commit, theme toggle, virtual-list wheel, copy, paste, all
  four navigation destinations, diagnostics copy, dangerous confirm modal cancel,
  confirmation, empty state and final focus/IME commit on the cleared screen.
- `desktop/scripts/headless-gate.sh <binary> <out-dir>` asserts keyed trees,
  Chinese text, navigation/setup diagnostics, scripted draft/paste and IME commit,
  modal cancel/confirm/empty state, no Rune warnings and valid PNGs.
- `desktop/scripts/release-perf-gate.py <release-binary> <out-dir>` measures and
  asserts release perf/cleanup budgets on macOS arm64 (headless light/script/scroll,
  real-window cold start, genuine idle 8 s/16 s CPU+RSS, real-window scripted input
  latency and quit cleanup), writing `perf-summary.json`.
- `desktop/scripts/window-perf-script.json` drives theme/navigation/refresh/cancel/
  modal-cancel/quit cleanup and input-time samples; `window-clipboard-script.json`
  remains the synthetic host clipboard pasteboard round trip (explicitly not
  physical Cmd+C/V or OS IME).

### D3 release budgets and results (macOS arm64, pinned Rune rev)

ADR-0019 names the 16.67 ms/60 fps frame budget and D0 release-measurement gates;
this delivery makes the derived budgets explicit in `release-perf-gate.py`.
Baseline = fixed-rev release spike (`desktop/src/main.rs` at base commit) re-built
and measured in this branch; final = D3 shell release binary. All values are
retained under `docs/status/evidence/min34/baseline-release/` and
`docs/status/evidence/min34/` (`perf-summary.json` is authoritative).

| Metric | Budget | Release baseline spike | Final D3 shell | Result |
| --- | --- | --- | --- | --- |
| Cold start `setup_ms` (max of 5) | ≤ 500 ms | 64 ms | 69 ms | PASS |
| Cold start `first_poll_ms` (max of 5) | ≤ 1000 ms | 106 ms | 110 ms | PASS |
| Idle 8 s CPU `user+sys` | — | 0.14 s | 0.16 s | reference |
| Idle 16 s CPU `user+sys` | ≤ 1.0 s | 0.16 s | 0.17 s | PASS |
| Idle 8→16 s marginal CPU | ≤ 0.10 s | 0.02 s | 0.01 s | PASS |
| Idle 16 s max RSS | ≤ 300 MiB | 165.2 MiB | 174.5 MiB | PASS |
| Idle 8→16 s RSS growth | ≤ 8 MiB | +64 KiB | −80 KiB | PASS |
| Idle heartbeat/events | heartbeat off, no periodic redraw | produced 0 / event 0 | produced 2 (initial snapshot+connection) / event 1 | PASS |
| Input-to-encoded p95 (real window, 25 samples) | ≤ 16.67 ms | not instrumented in spike (D0 gap) | 12.97 ms p95 / 17.19 ms max | PASS |
| Scripted interaction frame CPU p95 | ≤ 16.67 ms, 0 over-budget | 0.89 ms, 0/96 | 1.04 ms, 0/240 | PASS |
| Virtual-list scroll frame CPU p95 | ≤ 16.67 ms, 0 over-budget | 0.68 ms, 0/96 | 1.04 ms, 0/96 | PASS |
| Virtual-list mounted rows (10,000 data rows) | ≤ 64 | 23 at top / ≤33 during scroll | 33 during scroll | PASS |
| Headless light RSS | ≤ 256 MiB | 114.2 MiB | 123.8 MiB | PASS |
| Virtual-list scroll RSS | ≤ 256 MiB | 118.3 MiB | 128.7 MiB | PASS |
| Release binary size | ≤ 80 MiB | ~44 MiB | 44.27 MiB | PASS |

The baseline spike lacks per-input `Tx::input_time` telemetry; the D3 shell adds a
handler-timestamp fallback to `FrameEncoded` and measures real-window scripted
pointer/keyboard input latency directly. Scripted input is synthetic (`--window-
script`), not human physical input.

## 6. Explicit limits / blocked gates

- **Windows x64 real-window smoke: BLOCKED** in this environment (no Windows host
  or Windows-capable GUI/session). MIN-47's compile-only precheck remains the only
  Windows evidence; D3 does not claim Windows runtime/real-window support.
- **Physical OS IME (macOS Pinyin/Japanese, Windows Microsoft Pinyin): BLOCKED** —
  no human/physical keyboard harness here; headless `Ime::Preedit`/`Commit` and
  scripted Chinese typing are synthetic and explicitly not OS IME validation.
- **Physical Cmd/Ctrl+C/V/X/A, drag/selection, VoiceOver/accessibility, multi-
  monitor and real OS resize mechanics: BLOCKED** — synthetic host clipboard
  roundtrip and headless keyboard focus/Tab tests are the only evidence.
- **Developer ID signing/notarization, full `rune bundle`/installer and app-store/
  Gatekeeper acceptance: not attempted/blocked**; only local release binary
  performance is measured.
- **Real `proxybot-engine` data/profile wiring and D4/D5 full feature UI** are out
  of scope for MIN-34; D3 leaves the typed contract and placeholders. A future
  integration must satisfy §2.4 and re-run the full D3 gates.
- **Pinned Rune 1.99.1 toolchain / full transitive license gate / long-lived
  production soak** remain separate gates; this branch keeps the existing
  immutable pin/lock and license copies unchanged.
