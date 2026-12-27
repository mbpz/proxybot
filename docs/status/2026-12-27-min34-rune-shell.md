# MIN-34 (PB2-D3) — Rune D3 entry gate and modular production shell

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d3-rune-shell` at
  `.agents/worktrees/claude-pb2-d3-rune-shell`
- **Base:** `main@3562649` (MIN-39 accepted; `dce239a`/`5f46af6` merged). No main
  changes, push, Linear state change, tag/Release change, desktop/Rune integration
  into `minimal/`, changes to `proxybot-core`/`proxybot-engine`, or DeepSeek
  MIN-23 release/license worktree changes.
- **Status:** D3 entry gate and modular shell implemented and locally verified;
  **MIN-34 remains In Progress pending supervisor review/merge**.
- **Delivery commit:** the independent commit that adds this file (SHA reported to
  the supervisor).
- **Protocol / limits:** [`docs/desktop-shell-contract.md`](../desktop-shell-contract.md).

## 0. Result

1. **D3 entry gate — fixed Rune rev release measurements on macOS arm64 (M4,
   macOS 27.3.1, rustc/cargo 1.100.1, pinned `fe9b5cfd…`):**
   - Measured the baseline release spike (`desktop/src/main.rs` at base) and the
     final D3 release shell against explicit D0/ADR-0019-derived budgets in
     `desktop/scripts/release-perf-gate.py`.
   - **All release budgets pass**: cold start, idle CPU/RSS, real-window scripted
     input-to-encoded latency, virtual-list scroll frame CPU/RSS, mounted-row
     window, scripted interaction frame CPU, binary size.
   - No budget was exceeded and no emergency bridge/UI rewrite was required; the
     entry gate did identify one D0 measurement gap — the baseline spike lacked
     per-input `Tx::input_time` telemetry — so the shell added handler-timestamp
     fallback to `FrameEncoded` and now measures real-window input latency directly.
   - Final gate result: `MIN34_RELEASE_PERF_GATE_PASS`; full values/thresholds in
     `docs/status/evidence/min34/perf-summary.json` and `release-perf-gate.txt`.
2. **Modular production shell:** the 821-line `desktop/src/main.rs` is split into
   `rune_ui`, `app`, `bridge`, `navigation`, `theme`, `components`, `dialogs`,
   `diagnostics`, `lifecycle`, `redaction`, with a 28-line `main.rs`. Rune types stay
   in the desktop UI modules; no Rune dependency/type leaks into core/engine or
   `minimal/`. `desktop/Cargo.toml`, `desktop/Cargo.lock`, `rune-pin.json` and
   license copies are unchanged; `check_rune_pin.py` passes (7,594 blobs / 39
   crates / 50 git packages / 74 lock packages).
3. **Typed Tokio bridge:** dedicated one-worker Tokio task, metadata-only
   `AppSnapshot`, typed `BridgeEvent`/`BridgeCommand`/`BridgeOperation` outcomes,
   bounded event/command queues (8/16), coalescing/throttling, backpressure and peak
   metrics, cancellable delayed operations, disconnect/reconnect state machine,
   idempotent explicit shutdown/join with timeout/abort fallback and Drop cleanup.
   UI thread only renders/collects events and writes the small status file; no
   SQLite/TLS/socket/large-file work.
4. **Shell/feature contract:** Traffic/Devices/Gateway/Setup navigation and typed
   placeholders, light/dark tokens, loading/empty/error states, inline status and
   toast stack, dangerous confirmation modal, redacted diagnostic copy, and typed
   rejection for repeated clicks/actions during closing/disconnect. D4/D5 full
   feature UI is intentionally not implemented.
5. **Redaction boundary:** all diagnostics/errors/crash text/toasts/status strings
   pass through `RedactedText`; secret-injection tests cover Authorization bearer,
   Cookie, JSON token/password, body, PEM private key, WireGuard peer/PSK/endpoint,
   crash text and draft bytes. Draft/body text is never written to the status file.
6. **Automation/evidence:** 21 Rust tests, updated headless gate (PNG/tree/scripted
   interactions: navigation, resize [Rust], theme, Chinese typing/IME preedit+commit, copy/paste,
   keyboard focus/Tab, modal cancel/confirm, empty state, repeated clicks,
   disconnect/reconnect/cancel), release perf gate, real-window scripted
   input/quit/clipboard runs and boundary/no-listener probes. Windows real-window,
   physical IME/Cmd/VoiceOver, signing/notarization and full packaging remain
   **BLOCKED** and are not claimed.

## 1. D3 entry gate details

Thresholds are intentionally explicit in `desktop/scripts/release-perf-gate.py`:
ADR-0019 names the 16.67 ms/60 fps frame budget; the remaining release budgets
(cold start, idle CPU/RSS, scroll/input, binary size) are fixed in that gate as the
agreed D3 macOS arm64 budgets. Baseline release evidence was re-built from the base
spike and retained under `docs/status/evidence/min34/baseline-release/`; final
evidence is under `docs/status/evidence/min34/`.

| Metric | Budget | Release baseline spike | Final D3 shell | Gate |
| --- | --- | --- | --- | --- |
| Cold start `setup_ms` (max of 5) | ≤ 500 ms | 64 ms | 69 ms | PASS |
| Cold start `first_poll_ms` (max of 5) | ≤ 1000 ms | 106 ms | 110 ms | PASS |
| Idle 8 s CPU `user+sys` | reference | 0.14 s | 0.16 s | — |
| Idle 16 s CPU `user+sys` | ≤ 1.0 s | 0.16 s | 0.17 s | PASS |
| Idle 8→16 s marginal CPU | ≤ 0.10 s | 0.02 s | 0.01 s | PASS |
| Idle 16 s max RSS | ≤ 300 MiB | 165.2 MiB | 174.5 MiB | PASS |
| Idle 8→16 s RSS growth | ≤ 8 MiB | +64 KiB | −80 KiB | PASS |
| Idle heartbeat | off (`PB2_SPIKE_HEARTBEAT_MS=0`), no periodic redraws | produced 0/event 0 | heartbeat 0, produced 2 (initial snapshot+connection), event_count 1 | PASS |
| Real-window input-to-encoded p95 (25 samples) | ≤ 16.67 ms | not instrumented in spike | 12.97 ms (max 17.19 ms) | PASS |
| Scripted interaction frame CPU p95 | ≤ 16.67 ms, 0 over-budget | 0.89 ms, 0/96 | 1.04 ms, 0/240 | PASS |
| Virtual-list scroll frame CPU p95 (80 wheel events) | ≤ 16.67 ms, 0 over-budget | 0.68 ms, 0/96 | 1.04 ms, 0/96 | PASS |
| Mounted virtual rows (10,000 rows) | ≤ 64 | 23 top / ≤33 scrolling | 33 scrolling | PASS |
| Headless light first frame | ≤ 100 ms | 36.92 ms | 33.59 ms | PASS |
| Headless light RSS | ≤ 256 MiB | 114.2 MiB | 123.8 MiB | PASS |
| Virtual-list scroll RSS | ≤ 256 MiB | 118.3 MiB | 128.7 MiB | PASS |
| Scripted interaction RSS | ≤ 256 MiB | 117.3 MiB (old script) | 130.5 MiB | PASS |
| Release binary size | ≤ 80 MiB | ~44 MiB | 44.27 MiB (46,419,024 B) | PASS |

Notes:

- Idle runs are genuine idle real-window runs with heartbeats disabled
  (`PB2_SPIKE_HEARTBEAT_MS=0`): the bridge has no ticker timer, and status writes
  occur only at setup/first poll/auto-exit/quit hook. The final shell publishes its
  initial snapshot+connection events (2 produced / 1 event count) then no periodic
  events; marginal CPU/RSS over 8→16 s is flat within timer/sampling noise.
- Real-window input latency is measured from Rune's `Tx::input_time()` on press/
  input-change handlers (scripted wall-clock arrival) to `FrameEncoded::at()` via
  the shell's `on_frame_encoded` hook; native `FrameEncoded::input_to_frame` is used
  when present. The scripted baseline spike had no such telemetry; final values are
  synthetic scripted pointer/key input, not physical human timing.
- Virtual-list scroll/script benchmarks use `desktop/scripts/scroll-bench.json` and
  `desktop/scripts/headless-script.json` on the real release binary with
  `/usr/bin/time -l` RSS; logs retain Rune frame CPU percentiles and over-budget
  counts.
- No D3 release threshold was exceeded. The only entry-gate gap fixed was adding
  input-latency instrumentation as part of the shell bridge/lifecycle work.

## 2. Modular shell layout

| File | Lines (approx.) | Responsibility |
| --- | ---: | --- |
| `desktop/src/main.rs` | 28 | entry point, module declarations, `RUNE_REV` pin |
| `desktop/src/rune_ui.rs` | 57 | `RuneUi` adapter (`AppSpec`/`App`/`Runtime`, quit/close hooks, frame telemetry, headless runtime helper) |
| `desktop/src/app.rs` | ~977 | typed `AppState`/`AppConfig`, snapshot/operation/dialog/toast state, interaction methods, status document |
| `desktop/src/bridge.rs` | ~1355 | Tokio `EngineBridge`, `BridgeBackend`, typed snapshots/events/commands, bounded/coalescing queue, cancellation/reconnect/shutdown, metrics, unit tests |
| `desktop/src/navigation.rs` | 80 | `NavRoute`/keys/labels/placeholders |
| `desktop/src/theme.rs` | 154 | `ThemeMode`/`Tokens` palette/type/space/radius |
| `desktop/src/components.rs` | ~750 | header/sidebar/main/toolbar and four placeholder pages, virtual rows, input/diagnostics card |
| `desktop/src/dialogs.rs` | 152 | toast stack and dangerous confirmation modal |
| `desktop/src/diagnostics.rs` | ~485 | redacted diagnostics log, latency summaries, `StatusDocument` atomic writer |
| `desktop/src/lifecycle.rs` | 146 | setup/poll/on_key/auto-exit wake/quit cleanup/forced cleanup |
| `desktop/src/redaction.rs` | 247 | `RedactedText`/`redact_text` + secret pattern tests |
| `desktop/src/tests.rs` | ~693 | 11 headless/typed bridge/redaction/cleanup integration tests |

`RuneUi` is the only owner of Rune `App`/`AppSpec`/`Runtime`; core/engine and
`minimal/` remain Rune-free. `desktop/Cargo.toml` + `desktop/Cargo.lock` are
unchanged (no new crate/dependency); the fixed Rune rev/lock closure and six
license copies pass `desktop/scripts/check_rune_pin.py`. No D7 external control
port or IPC socket was added.

## 3. Typed Tokio bridge

- Dedicated one-worker Tokio runtime/task `pb2-tokio-bridge`; all backend snapshot/
  operation/reconnect/timer work runs off the UI thread.
- `AppSnapshot` contains only non-sensitive metadata: traffic row metadata
  (id/method/host/path/status/duration/source), device summary, gateway placeholder
  summary, setup summary, profile/schema labels, capabilities. No body/header/
  token/private-key/peer-config fields.
- Event queue: bounded capacity 8, UI drains ≤4/frame; `Snapshot` and `Metrics`
  coalesce into one queued slot; `Heartbeat`/`Connection`/`Operation`/`SnapshotError`
  are non-coalescible and overflow is counted in `dropped_full`.
- Command queue: bounded capacity 16, UI uses non-blocking `try_send`; typed
  `BridgeSubmitError` for queue full/closing/closed/not-connected/already-*/operation
  in progress/no operation in progress/backend unavailable. Duplicate refresh/clear/
  reconnect submissions are rejected before enqueue and surfaced as typed rejection
  toast/event.
- Metrics: `produced`, `coalesced`, `dropped_full`, `received`, `enqueued`,
  `queue_len`, `peak_queue`, command accepted/rejected, operations started/
  completed/failed/cancelled/rejected, reconnects, tasks started/stopped, closed.
- Operations: `Refresh`, `ClearTraffic` and `Reconnect` carry typed ids/kinds/
  outcomes (`Completed`/`Cancelled`/`Failed`/`Rejected`); `CancelOperation`
  cancels pending operations; `Disconnect` cancels pending work and emits typed
  connection state; commands during disconnected/connecting/reconnecting are
  rejected explicitly; reconnect success/failure emits fresh snapshot or redacted
  reason.
- Explicit close: `EngineBridge::shutdown` signals cancellation, waits ≤2 s for the
  task join, aborts only on timeout, drops Tokio runtime, closes queue, returns
  `BridgeShutdownReport`; `Drop` fallback and `AppState` Drop repeat the same path.
  `App::on_quit`/`on_close` call idempotent `lifecycle::quit_cleanup` and write
  `phase=stopped`, `tasks_started=1`, `tasks_stopped=true`, `bridge_closed=true`,
  `bridge_running=false`, `bridge_joined=true`, `quit_cleanup_count=1`.
- **D2 profile-lease boundary:** the desktop shell is not a profile owner and opens
  no SQLite/CA/listener/profile files on its UI thread. Running release probe:
  `lsof` showed no TCP listeners, no opened `history.sqlite`/CA/profile files and no
  child processes; a `kill -9` probe exits 137 with no left resources (stale status
  is expected on SIGKILL; deterministic in-process forced/Drop cleanup is covered by
  tests). The contract requires a future real-engine adapter to acquire the D2
  `ProfileLease` before bridge start and retain it in a bridge-owned guard dropped
  only after joined task/listener teardown. Evidence:
  `docs/status/evidence/min34/real-window/desktop-boundary-summary.txt`.

## 4. Shell, redaction and placeholders

- Header: title, light/dark `theme-toggle`, redacted diagnostics copy
  (`copy-diagnostics-button`), `quit-button` with repeated-click guard.
- Sidebar: Traffic/Devices/Gateway/Setup navigation with selected state and
  `bridge-status` counters; Cmd/Ctrl+1..4 shortcuts; navigation count; typed
  rejection when closing.
- Bridge toolbar: connection/operation/placeholder summary, `refresh-button`,
  `cancel-button`, `disconnect-button`, `reconnect-button`.
- Traffic placeholder: loading/ready/empty/error banners, 10,000-row metadata
  `virtual_rows` scroll list (33 mounted while scrolling), dangerous clear action
  with confirm modal, multiline Chinese draft input with `on_edit`/`on_input_change`,
  copy/paste buttons (synthetic clipboard plumbing).
- Devices placeholder: redacted device summary cards/empty state; no keys/peer
  config.
- Gateway placeholder: typed gateway state/transport/peer count/detail card; state
  loading/error paths; dangerous clear confirmation is shared via Traffic.
- Setup placeholder: profile/schema/port/capability summary, D2 ownership note,
  diagnostics card (`diagnostics-summary`) and redacted copy action; no profile
  database/CA access.
- Dialogs/toasts: max 8 toast stack with kind labels/dismiss buttons; modal
  `confirm-modal` (`role=dialog`, `confirm-cancel`, `confirm-confirm`, Escape closes);
  actions while closing return typed rejection and visible warning/status.
- Redaction: `RedactedText`/`redact_text` handles PEM private keys, Authorization/
  Cookie/API-key/token/secret/password/client-secret fields, bearer/credential
  prefixes, WireGuard peer config (`[Peer]`/`[Interface]`, PrivateKey/PresharedKey/
  PublicKey/Endpoint/AllowedIPs) and body/req_body/resp_body fields; all bridge error
  messages, connection reasons, operation failures, diagnostics events/crash notes,
  toast messages, status strings and copied diagnostics pass through it. Status file
  contains `draft_bytes` only, never `draft_text`. Tests inject secrets into backend
  failures, crash text and draft; verify no leak in diagnostics copy, status JSON,
  toast/event text, diagnostics summary or rendered tree (except intentional draft
  display for the user's own input).
- **D4/D5 explicitly out of scope:** the full Traffic/Devices/Gateway/Setup interfaces
  are placeholders; real engine wiring/UI actions remain D4/D5 against the typed
  `BridgeBackend`/snapshot/event contract.

## 5. Verification and evidence

### 5.1 Rust tests and static gates

- `cargo test --locked --offline --manifest-path desktop/Cargo.toml`: **21 passed**
  (3 bridge unit + 6 other module unit tests [redaction 2, diagnostics 2,
  navigation 1, theme 1] + 12 headless shell integration tests).
  - Covers headless navigation/resize/theme/Chinese draft, IME preedit+commit,
    Tab focus, copy/paste, modal Escape/cancel/confirm/empty state, loading/error
    states, real virtual-row scroll window, typed refresh/cancel/disconnect/
    reconnect/repeated-click states, bounded 5,000/10,000-event coalescing/peak,
    secrets redaction across all channels, quit hook cancellation/idempotence,
    Drop cleanup/drop-marker/queue close, bridge shutdown/closed rejection, draft
    body excluded from status.
- `cargo clippy --locked --offline --all-targets --no-deps -- -D warnings` on
  desktop: pass.
- `cargo fmt --manifest-path desktop/Cargo.toml --check`: pass.
- `python3 -I desktop/scripts/check_rune_pin.py`: pass (7,594 blobs, 39 crates,
  6 licenses, 74 lock packages, 50 Rune git packages at `fe9b5cfd…`; Lite no Rune).
- Engine/core boundary checks pass; `minimal/`, `crates/` and `desktop/Cargo.toml`/
  `Cargo.lock` untouched.
- Release build (`cargo build --release --locked --offline`) succeeded;
  release binary in evidence `perf-summary.json` is 46,419,024 B. Note the build was
  kept at `CARGO_TARGET_DIR=/private/tmp/min34-target` because the host pool volume
  was near full; no target artifacts are committed.

### 5.2 Release headless/smoke/perf evidence

- `sh desktop/scripts/headless-gate.sh <release-bin> docs/status/evidence/min34/headless`:
  pass, 3 PNGs + 4 trees, no tree warnings, asserts navigation/setup/diagnostics,
  scripted Chinese typing/paste and IME preedit+commit, modal cancel/confirm to
  `traffic-empty`, no confirm modal left open, toast stack present.
- `python3 desktop/scripts/release-perf-gate.py <release-bin> docs/status/evidence/min34`:
  **all 23 checks PASS** (`MIN34_RELEASE_PERF_GATE_PASS`), including binary size,
  headless light/script/scroll frame p95/RSS/over-budget/mounted rows, cold start
  5-run max, idle 8s/16s CPU/RSS/growth/events/cleanup and real-window scripted
  input p95/max/cleanup.
- Real-window scripted runs: `window-perf-script.json` (input samples 25, p95
  12.97 ms / max 17.19 ms, under budget; cleanup fields all true/stopped)
  and synthetic `window-clipboard-script.json` (draft 48→152 bytes, dark=true,
  cleanup fields true/stopped; overwrites host pasteboard with synthetic draft and
  is not physical Cmd+C/V or OS IME).
- `desktop-boundary-summary.txt`: no listeners/profile files/child processes while
  running; `SIGKILL` exit 137 with no leftover process/children/listeners.
- Evidence index (all under `docs/status/evidence/min34/`):
  `headless-gate.log`, `headless/*`, `headless-light*.log`, `scroll-bench.log`,
  `scroll/*`, `scripted-interaction*.log`, `release-perf-gate.txt`,
  `perf-summary.json`, `real-window/*`, `baseline-release/*`,
  `blocked-environment.txt`, `scope-boundary.txt`, `MANIFEST.sha256`.

### 5.3 Blocked / not claimed (environment limitation, not faked)

- **Windows x64 real-window runtime smoke: BLOCKED** — current host is macOS arm64
  with no Windows runtime/window or Windows rustup target installed (see
  `blocked-environment.txt`). MIN-47's Windows compile-only precheck remains
  historical; D3 does not claim Windows runtime UI validation.
- **Physical OS IME (Pinyin/Japanese/Windows IME), physical Cmd/Ctrl+C/V/X/A,
  drag/selection, VoiceOver/accessibility, multi-monitor, real OS resize: BLOCKED** —
  no physical/human input or accessibility harness here. Headless `Ime` preedit+
  commit, focus/Tab, copy/paste request plumbing, synthetic host clipboard roundtrip
  and headless resize are test automation only; they are not OS IME, physical
  keyboard or VoiceOver evidence.
- **Developer ID signing/notarization, `rune bundle`/installer distribution,
  pinned Rune 1.99.1 toolchain, full dependency/license clearance and long-lived
  soak** remain out of scope/blocked as documented in ADR-0019; this branch keeps
  the pin/lock and license copies unchanged.

## 6. Changed files and protected boundaries

- **New:** `desktop/src/{app,bridge,components,diagnostics,dialogs,lifecycle,
  navigation,redaction,rune_ui,tests,theme}.rs`, `desktop/scripts/
  release-perf-gate.py`, `desktop/scripts/window-perf-script.json`,
  `docs/desktop-shell-contract.md`, this report, `docs/status/evidence/min34/*`.
- **Modified:** `desktop/src/main.rs` (821-line spike → 28-line entry),
  `desktop/scripts/headless-gate.sh`, `desktop/scripts/headless-script.json`,
  `desktop/README.md`, root `README.md` / `README.zh-CN.md` (status/docs pointers),
  optional ADR-0019 gate note.
- **Unchanged:** `desktop/Cargo.toml`, `desktop/Cargo.lock`, `desktop/rune-pin.json`,
  `desktop/licenses/*`, `crates/` (core/engine), `minimal/`, `.github/`, release/
  package/install scripts, other worktrees. No main/push/Linear/tag/Release or
  desktop/Rune integration into `minimal/`.
