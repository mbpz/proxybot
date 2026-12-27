# ProxyBot native desktop shell (PB2-D3 / MIN-34)

**Status: D3 entry gate + modular production shell implemented on branch
`claude/pb2-d3-rune-shell` from `main@3562649`; pending supervisor review.**
It remains isolated from the shipping `minimal/` application: no Rune dependency,
source or build flag enters the Lite CLI, and the shipping product is unchanged.
The fixed Rune pin/lock (`fe9b5cfd5409a32d66958d3ecad4645197ae2c75`) is unchanged
from MIN-47. D4/D5 complete Traffic/Devices/Gateway/Setup interfaces are not part of
this issue; D3 leaves typed contracts and placeholders.

The protocol, bridge/redaction rules, budgets and explicit limits are in
[`docs/desktop-shell-contract.md`](../docs/desktop-shell-contract.md). The decision
record remains [ADR-0019](../docs/adr/0019-rune-native-ui-feasibility.md).

## D3 entry gate — release performance on macOS arm64

The fixed-revision baseline release spike (base `desktop/src/main.rs`) and final D3
release shell were measured on the same Apple M4 / macOS 27.3.1 host, Homebrew
rustc/cargo 1.100.1, no `RUNE_BUILD_REV`/`RUNE_DYLIB_ABI_FINGERPRINT` overrides.
`desktop/scripts/release-perf-gate.py` records the explicit D3 budgets and asserts
them. Baseline evidence is in `docs/status/evidence/min34/baseline-release/`; final
evidence is in `docs/status/evidence/min34/` (`perf-summary.json` authoritative).

| Area | Budget | Release baseline spike | Final D3 shell |
| --- | --- | --- | --- |
| Cold start `setup_ms` max of 5 | ≤ 500 ms | 64 ms | 69 ms |
| Cold start `first_poll_ms` max of 5 | ≤ 1000 ms | 106 ms | 110 ms |
| Idle 16 s CPU (user+sys) | ≤ 1.0 s | 0.16 s | 0.17 s |
| Idle 8→16 s marginal CPU | ≤ 0.10 s | 0.02 s | 0.01 s |
| Idle 16 s max RSS | ≤ 300 MiB | 165.2 MiB | 174.5 MiB |
| Idle 8→16 s RSS growth | ≤ 8 MiB | +64 KiB | −80 KiB |
| Idle heartbeat/events (`PB2_SPIKE_HEARTBEAT_MS=0`) | no periodic redraw | produced 0 / event 0 | heartbeat 0, produced 2 (initial snapshot+connection), event 1 |
| Real-window input-to-encoded p95 (25 samples) | ≤ 16.67 ms | not instrumented in spike | 12.97 ms p95 / 17.19 ms max |
| Scripted interaction frame CPU p95 | ≤ 16.67 ms, 0 over | 0.89 ms, 0/96 | 1.04 ms, 0/240 |
| Virtual-list scroll frame CPU p95 | ≤ 16.67 ms, 0 over | 0.68 ms, 0/96 | 1.04 ms, 0/96 |
| Mounted virtual rows (10,000) | ≤ 64 | ≤33 | 33 |
| Headless light first frame | ≤ 100 ms | 36.92 ms | 33.59 ms |
| Headless light RSS | ≤ 256 MiB | 114.2 MiB | 123.8 MiB |
| Virtual-list scroll RSS | ≤ 256 MiB | 118.3 MiB | 128.7 MiB |
| Release binary size | ≤ 80 MiB | ~44 MiB | 44.27 MiB |

All D3 budgets pass (`MIN34_RELEASE_PERF_GATE_PASS`). The baseline spike lacked
per-input `Tx::input_time` telemetry; the shell adds a handler-timestamp fallback to
`FrameEncoded::at()` and measures scripted real-window pointer/key input latency.
The input values are synthetic scripted events, not physical human timing.

## Production shell modules

The former 821-line `desktop/src/main.rs` is now a 28-line entry point over:

- `src/rune_ui.rs` — `RuneUi` adapter: Rune `App`/`AppSpec`/`Runtime`, lifecycle
  hooks, headless runtime helper and frame-encoded telemetry wiring.
- `src/app.rs` — typed `AppState`/`AppConfig`, snapshot/operation/dialog/toast state,
  navigation/theme/quit/bridge interactions and status document assembly.
- `src/bridge.rs` — dedicated Tokio `EngineBridge`, typed `BridgeBackend` /
  `BridgeCommand` / `BridgeEvent` / `AppSnapshot`, bounded event/command queues,
  coalescing/throttling, backpressure metrics, cancellation, reconnect, explicit
  close/join and Drop cleanup.
- `src/navigation.rs` — Traffic/Devices/Gateway/Setup route contract and placeholder
  metadata.
- `src/theme.rs` — light/dark semantic tokens (colors, spacing, radii, typography).
- `src/components.rs` — header, sidebar/navigation, bridge toolbar, four placeholder
  pages, virtual rows, draft/IME copy-paste card, diagnostics card.
- `src/dialogs.rs` — toast stack and dangerous confirmation modal.
- `src/diagnostics.rs` — redacted diagnostics log, bounded latency telemetry,
  `StatusDocument` and atomic status writer.
- `src/lifecycle.rs` — setup/poll/on_key/auto-exit wake, idempotent quit/close
  cleanup, forced cleanup and bridge shutdown/join.
- `src/redaction.rs` — `RedactedText` and the secret-redaction choke point.
- `src/tests.rs` — headless shell/bridge/redaction/cleanup integration tests.

Rune types remain in the desktop UI modules; `proxybot-core`, `proxybot-engine` and
`minimal/` remain Rune-free, and `desktop/Cargo.toml`/`Cargo.lock` are unchanged.

## Bridge boundary

- The UI thread only renders `AppState`, routes input, drains at most 4 queued
  events per frame, and writes the small atomic status file. It never opens SQLite,
  TLS/sockets, listeners or large files.
- The Tokio task owns the injected `BridgeBackend` (D3 ships a deterministic
  `MockEngineBackend` with metadata-only placeholders). Typed snapshots contain no
  bodies/headers/tokens/keys/peer configuration. Coalescible `Snapshot`/`Metrics`
  events replace a queued slot; non-coalescible `Heartbeat`/`Connection`/`Operation`/
  `SnapshotError` events count overflow in `dropped_full`; command admission is
  non-blocking with typed `BridgeSubmitError`.
- Refresh/ClearTraffic operations are cancellable; cancel, disconnect, reconnect,
  repeated clicks and closing-state actions are typed and visible through
  operation/toast/status state. `EngineBridge::shutdown()` cancels and joins the task
  with a 2 s bound, returns `BridgeShutdownReport`, and is reused by `Drop` and
  `App::on_quit`/`on_close`.
- **D2 profile lease boundary:** the D3 shell is not a profile owner and opens no
  SQLite/CA/listener/profile files. A future real-engine adapter must acquire
  `ProfileLease` before bridge start and retain it in a bridge-owned guard released
  only after joined task/listener teardown. Release probes show no TCP listeners,
  no opened profile/SQLite/CA files and no child processes while running, and no
  leftovers after SIGKILL (`docs/status/evidence/min34/real-window/
  desktop-boundary-summary.txt`).

## UI shell and redaction

- Navigation Traffic/Devices/Gateway/Setup (`nav-*`, selected state, Cmd/Ctrl+1..4)
  with typed loading/empty/error states, inline toolbar status, toast stack
  (`toast-*`, dismiss), and `confirm-modal` dangerous confirmation (cancel/Escape/
  confirm) for clearing traffic.
- Traffic placeholder has a 10,000-row metadata `virtual_rows` list (33 mounted
  while scrolling), multiline Chinese draft input with IME/copy/paste self-test;
  Devices/Gateway/Setup are typed placeholders (setup includes redacted diagnostics
  copy). Full D4/D5 feature UI is intentionally not implemented.
- All diagnostic/error/crash/toast/status strings go through `RedactedText`:
  Authorization/Cookie/API-key/token/secret/password fields, bearer/credential
  prefixes, PEM private-key blocks, WireGuard peer/PSK/endpoint config and body/
  req_body/resp_body fields are redacted. Status contains `draft_bytes` only and
  never draft/body text. Secret-injection tests cover diagnostics copy, status,
  toast/log/event text, crash notes and rendered tree (except the draft the user is
  editing).
- Repeated clicks, disconnect/command rejection, closing-state actions, cancellation
  and reconnect duplicate attempts all produce typed rejection/state messages rather
  than silent no-ops; quit cleanup is idempotent (`quit_cleanup_count=1`).

## Build, test and gates

```bash
# Tests, clippy, fmt (run from the repository root)
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --manifest-path desktop/Cargo.toml
CARGO_PROFILE_DEV_DEBUG=0 cargo clippy --locked --all-targets --no-deps \
  --manifest-path desktop/Cargo.toml -- -D warnings
cargo fmt --manifest-path desktop/Cargo.toml --check

# Release binary + deterministic headless gate
cargo build --release --locked --manifest-path desktop/Cargo.toml
BIN=desktop/target/release/proxybot-desktop-spike
sh desktop/scripts/headless-gate.sh "$BIN" docs/status/evidence/min34/headless

# Release performance/cleanup budgets (real macOS window + headless)
python3 desktop/scripts/release-perf-gate.py "$BIN" docs/status/evidence/min34

# Fixed pin/lock closure and license copies
python3 -I desktop/scripts/check_rune_pin.py
```

Headless commands:

```bash
BIN=desktop/target/release/proxybot-desktop-spike
PB2_BRIDGE_REFRESH_DELAY_MS=0 PB2_SPIKE_HEARTBEAT_MS=0 \
"$BIN" --script desktop/scripts/headless-script.json \
  --snap out.png --tree out-tree.json --size 920x720 --scale 1 --at 4.0 --settle
```

Real-window scripted runs (synthetic input; not physical keyboard/IME):

```bash
# Input latency + navigation/refresh/cancel/modal cancel/quit cleanup
PB2_SPIKE_HEARTBEAT_MS=0 PB2_BRIDGE_REFRESH_DELAY_MS=250 \
PB2_SPIKE_STATUS_FILE=$PWD/docs/status/evidence/min34/real-window/status-window-perf.json \
"$BIN" --window-script desktop/scripts/window-perf-script.json

# Synthetic host clipboard copy→paste round trip (overwrites host pasteboard)
PB2_SPIKE_HEARTBEAT_MS=0 PB2_SPIKE_EXIT_AFTER_MS=6000 \
PB2_SPIKE_STATUS_FILE=$PWD/docs/status/evidence/min34/real-window/status-window-clipboard.json \
"$BIN" --window-script desktop/scripts/window-clipboard-script.json
```

Status JSON includes route/theme/connection/operation/dialog/draft-bytes, bridge
counters/cleanup flags, setup/first-poll timing, window size and frame/input latency
summaries; draft/body content and secrets are excluded/redacted.

## Explicitly blocked / not claimed

- **Windows x64 real-window runtime smoke: BLOCKED** (no Windows host/window or
  Windows rustup target in this environment). MIN-47 compile-only precheck remains
  historical; no Windows runtime UI validation is claimed.
- **Physical OS IME (Pinyin/Japanese/Windows IME), physical Cmd/Ctrl+C/V/X/A,
  drag/selection, VoiceOver/accessibility, multi-monitor and real OS resize:
  BLOCKED** — no human/physical input or accessibility harness here. Headless IME
  preedit/commit, focus/Tab, synthetic clipboard and headless resize are synthetic
  automation, not OS IME or VoiceOver evidence.
- **Developer ID signing/notarization, `rune bundle`/installer flow, pinned Rune
  1.99.1 toolchain, full transitive license gate and long-lived soak** remain
  out of scope/blocked; the Rune pin, lock, license copies and `minimal/` are
  unchanged. Do not silently switch to egui; a fallback choice needs its own ADR.

## Historical D0 / MIN-43 / MIN-47 records

The original feasibility spike evidence remains under `desktop/artifacts/` and
`docs/status/evidence/min47/` (debug D0/MIN-43 measurements, MIN-47 clean git-source
build and Windows compile precheck, pin/license closure). D0/MIN-43 debug-only
claims are historical and are not release performance evidence; the D3 release
measurements above supersede them for performance. The single pin manifest is
`desktop/rune-pin.json`, checker `desktop/scripts/check_rune_pin.py`, license record
`desktop/licenses/` + `desktop/THIRD_PARTY_NOTICES.md`, and historical artifacts
`desktop/artifacts/MANIFEST.sha256`.
