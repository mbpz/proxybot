# 0019. Native desktop UI feasibility: Rune spike (PB2-D0 / MIN-32 + MIN-43 + MIN-47 gate)

- **Status:** Proposed — **Conditional-Go for D1; D3 modular shell with real
  engine/ProfileLease/Store/listeners backend and macOS arm64 entry gate implemented on a
  review branch (MIN-34 + real-engine follow-up); not accepted for shipping.** Neither
  unconditional Go nor No-Go.
- **Date:** 2026-12-26 (MIN-32 initial; MIN-43 review remediation folded into this single
  ADR-0019); MIN-47 gate update 2026-12-27; MIN-34 D3 entry-gate/shell update 2026-12-27
- **Related:** MIN-32, MIN-34, MIN-43, MIN-47, PB2-D0, PB2-D1, PB2-D3, ADR-0004, ADR-0006, ADR-0012, ADR-0014

## Context

ProxyBot's shipping application remains `minimal/` (Rust CLI + embedded local web UI,
macOS and Windows x64; Gateway Beta macOS-only). MIN-32 asked whether a native Rust
desktop client using [`anomalyco/rune`](https://github.com/anomalyco/rune) is feasible
without committing to a rewrite or touching the Lite release line. MIN-43 is the review
remediation of that spike: real quit-path bridge join evidence, restoring the pinned
`crates/rune-preview/build.rs`, closure-wide blob pin verification, genuinely idle
measurements, synthetic system-clipboard round trip, consolidation of evidence/ADR/
README/manifest/licenses, and cleanup of stale workarounds. MIN-47 closes the D1
clean git-source hard gate and records the Windows x64 compile precheck; Windows
runtime/real-window evidence is still a D3 gate.

Constraints: do not modify `main`, Linear, releases or `minimal/`; do not put Rune in
`minimal/`; do not change system proxy/pf/forwarding/launchd/keychain/CA state; do not
default-switch to egui; do not present headless, scripted or synthetic results as real
human/device/IME validation.

Pinned upstream: `anomalyco/rune` commit
`fe9b5cfd5409a32d66958d3ecad4645197ae2c75` (2026-12-23), MIT; 39-crate active closure
with features `a11y-tree`, `cpu-boot`, `full-runtime`, `headless`, `json`,
`metal-backend`, `png`, `text-edit`, `text-full`, `tooling`, `virtual-list`; no upstream
patches; optional `psychoscript` companion inactive. The real
`crates/rune-preview/build.rs` is restored from the pinned git blob (`a47f815…`), so the
spike builds/tests **without** `RUNE_BUILD_REV` or
`RUNE_DYLIB_ABI_FINGERPRINT` environment overrides.

## Decision

1. **Conditional-Go for D1 only; hold D3.** Continue only a bounded `RuneUi` adapter /
   discovery slice. Do **not** begin D3 production native-desktop investment, replace
   the Web UI, alter the Lite line, or add Rune to `minimal/` until the gates below are
   met and a follow-up ADR is accepted.
2. **Isolation / `RuneUi` boundary.** Future Rune code stays in a separate Desktop crate
   behind a `RuneUi` adapter boundary that owns rendering, input/IME/clipboard host
   hooks, event loop, headless tooling and packaging. Core capture/persistence/gateway
   logic must not depend on Rune types (`El`, `Cx`, `Runtime`, `AppSpec`, etc.).
3. **No egui default switch.** egui is not adopted here. If the Rune track fails a
   gate, stop and write a follow-up ADR choosing between the existing embedded web UI
   and a separately evaluated native toolkit; do not silently swap UI frameworks.
4. **Exit and lifecycle contract.** Real window exit must cancel and join the Tokio
   bridge through the Rune quit path (`App::on_quit`/`on_close` idempotent cleanup),
   never by a Tokio task self-timer. Auto-exit wakes the UI, `poll` calls `tx.quit()`,
   and the Quit button calls the same `tx.quit()` path. Final status must prove
   `tasks_started=1`, `tasks_stopped=true`, `bridge_closed=true`,
   `bridge_running=false`, `bridge_joined=true`, `quit_cleanup_count=1`,
   `phase="stopped"`. Headless Drop cancellation remains tested.
5. **Pin and upgrade policy.** Pin only immutable 40-character commits (never
   `dev`/branches/tags). Update `desktop/Cargo.toml` + `desktop/Cargo.git.toml`
   (fixed git URL + rev), `desktop/Cargo.lock`, `desktop/rune-pin.json`, and
   `desktop/src/main.rs` (`RUNE_REV`) together;
   verify the full active-closure git blob set (currently 7,594 blobs across 39 crates,
   including `build.rs`, assets and manifests) and the six license/notice copies;
   regenerate checksums with `--write` after an intentional update; rerun tests,
   clippy, fmt, headless gate and macOS + Windows validation. Rune never enters
   `minimal/`. Companion crates require their own immutable pin and only enter when a
   selected feature activates them. Environment-variable fake fingerprints or
   `local-spike-fixture` values are not a production path.
6. **Platform boundary.** Verified locally on macOS arm64 with a debug binary and
   rustc/cargo 1.100.1 (Rune `rust-toolchain.toml` pins 1.99.1). **MIN-47:** clean
   git-source build on macOS (isolated `CARGO_HOME`/target, real
   `rune-preview/build.rs`, no `RUNE_BUILD_REV`/`RUNE_DYLIB_ABI_FINGERPRINT` override)
   **PASS**; Windows x64 **compile check PASS** (isolated rustup 1.100.1 +
   `x86_64-pc-windows-msvc`; clean git-source desktop incl.
   `rune-win32`/`rune-win-com`, and `crates/proxybot-core`). Windows **runtime /
   real-window** smoke is still unverified. Linux, mobile, release performance, real
   OS IME, physical Cmd+C/V, accessibility, full `rune bundle`/`rune-mac`, Developer
   ID signing/notarization, and long-lived soak remain unverified.
7. **License boundary.** Rune is MIT; Inter and IBM Plex Mono are SIL OFL 1.1;
   `rune-a11y` and `rune-svg` have their own notices; Tokio is MIT. Six verbatim
   license/notice copies live in `desktop/licenses/` and are checked against the pinned
   source; full transitive license/supply-chain clearance is still required before
   shipping.

### D1/D3 gates and blockers

- **D1 hard gate — clean git-source build: PASS (MIN-47, 2026-12-27).**
  `desktop/Cargo.toml` and `desktop/Cargo.git.toml` pin
  `https://github.com/anomalyco/rune` at `rev=fe9b5cfd…`; `desktop/Cargo.lock` is the
  generated git+https lock (74 packages, 50 Rune git packages). In an isolated
  `CARGO_HOME`/target, `cargo generate-lockfile -vv` (37.94 s), `cargo check --locked`
  (30.09 s) and `cargo test --locked` (7/7) passed with the `RUNE_*` overrides unset;
  the real `crates/rune-preview/build.rs` emitted `RUNE_BUILD_REV=fe9b5cfd…` and
  `RUNE_DYLIB_ABI_FINGERPRINT=hot-disabled`; the cargo git checkout is at the pinned
  HEAD with no tracked edits. Reproduce with `desktop/scripts/git-source-gate.sh`;
  evidence in `docs/status/evidence/min47/` and
  `docs/status/2026-12-27-min47-rune-git-source-windows-gate.md`.
- **D3 entry gate / modular shell (MIN-34 branch from `main@3562649`, pending review):**
  release-budget measurements pass locally on macOS arm64 for cold start, idle
  CPU/RSS, real-window scripted input-to-encoded latency, virtual-list scroll
  CPU/RSS and binary size (`desktop/scripts/release-perf-gate.py`,
  `docs/status/evidence/min34/`, 27/27 checks PASS); `desktop/src/main.rs` split into
  `RuneUi` adapter, app/state, Tokio bridge, real `EngineBackend`, navigation,
  theme/tokens, components, dialogs/toasts, diagnostics/lifecycle and redaction
  modules with typed bridge/cleanup/redaction contracts
  (`docs/desktop-shell-contract.md`). Supervisor review follow-up adds allowed local
  `proxybot-core`/`proxybot-engine` path deps and refreshed lock/pin hash, real
  `ProfileLease`→`Engine::open_with_profile`→`CaptureRuntime` (`with_profile_lease`)
  lifecycle with bridge-owned guard release after runtime/engine/event/worker join,
  real Setup/Sources/ListRequests/ListDevices/GatewayStatus/ClearCaptures mapping +
  worker event stream, typed `profile_busy`/`profile_schema` errors with no
  Mock fallback; reconnect adopts a newly opened event stream and preserves the existing one on None (26 desktop tests incl. Busy→release→Reconnect real-request auto-refresh + engine/minimal regressions pass). Engine worker
  idle poll fallback raised 50→500 ms after real-engine idle CPU gate. D4/D5 full
  feature UI, real Gateway controls and D2 discovery publication remain out of scope
  for MIN-34; Windows real-window, physical IME/Cmd/VoiceOver, signing/notarization
  and full packaging remain blocked/unverified.
- **D3 remaining gates:** Windows x64 **real-window** smoke (compile precheck PASS
  in MIN-47; runtime still BLOCKED/unverified); real OS IME, physical
  clipboard/drag/selection, accessibility/VoiceOver, resize/multi-window (BLOCKED in
  MIN-34 environment); Developer ID signing/notarization and supported
  bundle/installer flow; pinned toolchain 1.99.1 validation; full dependency/license
  gate; long-lived soak/memory behavior beyond the measured idle/scripted runs.

### `RuneUi` adapter fallback conditions

Stop the Rune track and return to the existing embedded Web UI (or evaluate another
toolkit only via a new ADR) if any of these occur:

- the immutable git pin cannot be fetched/built reproducibly in CI from
  `Cargo.git.toml` + locked `Cargo.lock` without local sparse placeholders or
  environment workarounds;
- Windows x64 does not compile and pass a real-window scripted smoke;
- real OS IME preedit/commit, physical system clipboard, focus/selection, resize or
  accessibility behavior regresses or needs unmaintainable host-specific hacks;
- release-build cold start, idle CPU/RSS, virtual-list scroll or packaging size misses
  an agreed budget;
- Developer ID signing/notarization or a supported `rune bundle`/installer flow cannot
  be reproduced;
- Rune API churn/upstream risk or bundled-asset licensing cannot be maintained under
  the pin-upgrade policy;
- the adapter leaks Rune types/event-loop coupling into core logic or forces changes to
  `minimal/`.

## Evidence

Full detail and caveats are in [`desktop/README.md`](https://github.com/mbpz/proxybot/blob/main/desktop/README.md). All
measurements below are **debug** builds; no release measurement is claimed.

- **Pin/build:** `python3 -I desktop/scripts/check_rune_pin.py` → 7,594 pinned git blobs
  across 39 crates, 74 lock packages (50 Rune git packages from the pinned rev), six
  license/notice copies matching pinned source, `Cargo.toml` + `Cargo.git.toml` fixed
  URL+rev, Lite `minimal/` clean; build/test succeed without
  `RUNE_BUILD_REV`/`RUNE_DYLIB_ABI_FINGERPRINT`
  (`docs/status/evidence/min47/pin-check.log`, `desktop/rune-pin.json`,
  `desktop/licenses/`). **MIN-47 clean git-source build PASS** (37.94 s lock gen,
  30.09 s check, 7/7 tests; real `rune-preview/build.rs` emitted the revision/hot-disabled
  fingerprint; `docs/status/evidence/min47/`). The historical D0 incomplete-fetch log at
  `desktop/artifacts/logs/cargo-git-fetch-incomplete.log` is superseded.
- **Runtime tests:** 7/7 pass (`cargo test --locked --manifest-path desktop/Cargo.toml`):
  Chinese/tree rendering, IME preedit+commit/theme, copy + clipboard-read paste,
  virtual-row window/scroll, Tokio delivery + Drop cancellation, bounded queue drops,
  and quit-hook explicit cancel/join.
- **Real exit evidence:** auto-exit, scripted Quit button, clipboard script, CPU-only
  and bundle dry-run statuses all show `phase="stopped"`, `tasks_started=1`,
  `tasks_stopped=true`, `bridge_closed=true`, `bridge_running=false`,
  `bridge_joined=true`, `quit_cleanup_count=1`
  (`desktop/artifacts/real-window/status-*.json`, `bundle-dry-run/status.json`). Quit
  button script exits with `last_event="quit button"` and no auto-exit timer.
- **Headless:** deterministic PNG/tree (`234308fd…` / `4b0828e4…`), scripted Chinese
  typing/theme/scroll, semantic gate passes (`desktop/scripts/headless-gate.sh`),
  CPU-vs-GPU snapshot drift 64/662,400 pixels max 1
  (`desktop/artifacts/`; 39-crate closure check).
- **Large list:** 10,000-row `virtual_rows`; scroll benchmark mounted 33 rows
  (790–822) while animating; debug p95 13.78 ms with 1/87 post-first frames over
  16.67 ms — a release-measurement signal, not a pass.
- **Clipboard:** synthetic real-window `--window-script` Copy→Paste against the host
  pasteboard path grew draft 48→152 bytes with duplicated text
  (`desktop/artifacts/real-window/status-window-clipboard.json`,
  `window-clipboard-dark.png`). This overwrites host pasteboard with synthetic text; it
  is not physical Cmd+C/V and not OS IME.
- **Idle:** `PB2_SPIKE_HEARTBEAT_MS=0` with no periodic status redraws: 8 s and 16 s
  runs produced/received 0 events; 8 s: 0.23 s user + 0.05 s sys, max RSS 204,111,872 B;
  16 s: 0.23 s + 0.06 s, max RSS 204,210,176 B; marginal +0.01 s CPU over +7.95 s
  (≈0.13% of one core at 0.01 s timer granularity) / +98,304 B RSS
  (`desktop/artifacts/real-window/idle-8000-*`, `idle-16000-*`). The 250 ms heartbeat run
  is active/heartbeat smoke only (`status-heartbeat-smoke.json`), not idle.
- **Bundle dry-run (debug):** ad-hoc signed, `codesign --verify` rc 0,
  `TeamIdentifier=not set`, `spctl --assess` rejected rc 3, bundled launch rc 0 with
  hook cleanup true/stopped (`desktop/artifacts/bundle-dry-run/`); not Developer ID
  signed/notarized; `scripts/mac-app`/`rune bundle` live flow not run.
- **Windows x64 compile (MIN-47): PASS** — isolated rustup 1.100.1 +
  `x86_64-pc-windows-msvc`; clean git-source desktop `cargo check --target
  x86_64-pc-windows-msvc` 25.00 s (incl. `rune-win32`, `rune-win-com`,
  `rune-window`) and `crates/proxybot-core` Windows check 3.86 s; both exit 0.
  Compile-only: no Windows runtime/real-window claim
  (`docs/status/evidence/min47/windows-check-desktop.log`,
  `windows-check-core.log`). The historical D0 E0463 log remains at
  `desktop/artifacts/platform/windows-x64-check.log`.
- **D3 macOS arm64 release entry gate (MIN-34 real-engine follow-up, pending review):
  PASS locally** — pinned release shell with real `proxybot-engine` backend:
  cold start `setup_ms` max 114 ms / `first_poll_ms` max 193 ms; idle 16 s CPU
  0.26 s, RSS 179.4 MiB (growth −96 KiB); real-window synthetic
  input-to-encoded p95 13.23 ms / max 15.10 ms; virtual-list scroll p95 1.27 ms
  with 0/96 over-budget frames, 33 mounted rows, RSS 135.3 MiB; headless light
  first frame 47.97 ms / RSS 131.6 MiB; release binary 54.69 MiB (57,346,960 B);
  27/27 perf checks PASS (`MIN34_RELEASE_PERF_GATE_PASS`), 26 desktop tests
  passed, engine + minimal regression suites passed, pin check passed (307 lock
  packages, 50 Rune git packages, allowed proxybot-core/engine path packages).
  Baseline pinned release spike retained under
  `docs/status/evidence/min34/baseline-release/`; final evidence under
  `docs/status/evidence/min34/` (`perf-summary.json`). Windows real-window,
  physical OS IME/Cmd/VoiceOver and signing/notarization remain BLOCKED/unverified;
  D3 shell is on a separate review branch, not integrated into `minimal/`.
- **Gates:** desktop tests 7/7, clippy `-D warnings` (`--no-deps`), fmt, headless gate,
  pin; minimal tests 150 passed / 6 ignored and clippy pass
  (`desktop/artifacts/logs/final-gates.log`); MIN-47 clean git-source build + Windows
  x64 compile precheck PASS (`docs/status/evidence/min47/`).

## Consequences

- Positive: the spike demonstrates Rune can render Chinese, handle multiline text and
  IME runtime semantics, virtualize 10k rows, switch themes, run a cancellable bounded
  Tokio bridge with proven quit-hook join, round-trip a synthetic host clipboard copy/
  paste, run a real macOS window with CPU fallback and ad-hoc bundle dry-run, and
  produce deterministic headless PNG/tree/script artifacts with full-closure pin checks.
- Negative/open: early git-only dependency with full git fetch risk, pre-1.0 API/tooling
  churn, no Windows validation, unverified real OS IME/physical clipboard/a11y/signing,
  debug-only performance evidence, and incomplete transitive license audit. These are
  explicit gates; D1 discovery is allowed, D3 is held.
- Shipping product unchanged: `minimal/` untouched, no Rune dependency or generated
  binary committed, no system state altered.
