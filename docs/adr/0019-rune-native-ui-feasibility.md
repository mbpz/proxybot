# 0019. Native desktop UI feasibility: Rune spike (PB2-D0 / MIN-32 + MIN-43)

- **Status:** Proposed — **Conditional-Go for D1 only; D3 held; not accepted for
  shipping.** Neither unconditional Go nor No-Go.
- **Date:** 2026-12-26 (MIN-32 initial; MIN-43 review remediation folded into this single
  ADR-0019)
- **Related:** MIN-32, MIN-43, PB2-D0, ADR-0004, ADR-0006, ADR-0012, ADR-0014

## Context

ProxyBot's shipping application remains `minimal/` (Rust CLI + embedded local web UI,
macOS and Windows x64; Gateway Beta macOS-only). MIN-32 asked whether a native Rust
desktop client using [`anomalyco/rune`](https://github.com/anomalyco/rune) is feasible
without committing to a rewrite or touching the Lite release line. MIN-43 is the review
remediation of that spike: real quit-path bridge join evidence, restoring the pinned
`crates/rune-preview/build.rs`, closure-wide blob pin verification, genuinely idle
measurements, synthetic system-clipboard round trip, consolidation of evidence/ADR/
README/manifest/licenses, and cleanup of stale workarounds.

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
   `dev`/branches/tags). Update `desktop/Cargo.git.toml` (fixed URL + rev template),
   `desktop/rune-pin.json`, `desktop/src/main.rs` (`RUNE_REV`) and the lock together;
   verify the full active-closure git blob set (currently 7,594 blobs across 39 crates,
   including `build.rs`, assets and manifests) and the six license/notice copies;
   regenerate checksums with `--write` after an intentional update; rerun tests,
   clippy, fmt, headless gate and macOS + Windows validation. Rune never enters
   `minimal/`. Companion crates require their own immutable pin and only enter when a
   selected feature activates them. Environment-variable fake fingerprints or
   `local-spike-fixture` values are not a production path.
6. **Platform boundary.** Verified locally on macOS arm64 with a debug binary and
   Homebrew rustc/cargo 1.100.1 (Rune `rust-toolchain.toml` pins 1.99.1; no rustup
   here). Windows x64 is **BLOCKED** (no Windows target std/core; Windows-only Rune
   sources not in macOS sparse closure), no Windows compile/run is claimed. Linux,
   mobile, release performance, real OS IME, physical Cmd+C/V, accessibility, full
   `rune bundle`/`rune-mac`, Developer ID signing/notarization, and long-lived soak
   remain unverified.
7. **License boundary.** Rune is MIT; Inter and IBM Plex Mono are SIL OFL 1.1;
   `rune-a11y` and `rune-svg` have their own notices; Tokio is MIT. Six verbatim
   license/notice copies live in `desktop/licenses/` and are checked against the pinned
   source; full transitive license/supply-chain clearance is still required before
   shipping.

### D1/D3 gates and blockers

- **D1 hard gate — clean git-source build:** the local verified build uses path-source
  `desktop/Cargo.toml` against the pinned sparse checkout; `Cargo.git.toml` is the
  fixed `https://github.com/anomalyco/rune` + `rev=fe9b5cfd…` template, but a full
  Cargo git fetch was interrupted on the slow network (~8.4 MB). Regenerate
  `Cargo.lock` from `Cargo.git.toml` and build in normal CI before D1 is closed.
- **D3 gates:** release-build performance budgets (cold start, idle CPU/RSS, virtual
  list scroll, binary/packaging size); Windows x64 compile + real-window smoke; real
  OS IME, physical clipboard/drag/selection, accessibility, resize/multi-window;
  Developer ID signing/notarization and supported bundle/installer flow; pinned
  toolchain 1.99.1 validation; full dependency/license gate; soak/memory behavior.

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

Full detail and caveats are in [`desktop/README.md`](../../desktop/README.md). All
measurements below are **debug** builds; no release measurement is claimed.

- **Pin/build:** `python3 -I desktop/scripts/check_rune_pin.py` → 7,594 pinned git blobs
  across 39 crates, 74 lock packages, six license/notice copies matching pinned source,
  `Cargo.git.toml` fixed URL+rev, Lite `minimal/` clean; build/test succeed without
  `RUNE_BUILD_REV`/`RUNE_DYLIB_ABI_FINGERPRINT` (`desktop/artifacts/logs/pin-check.log`,
  `desktop/rune-pin.json`, `desktop/licenses/`). Full Cargo git fetch remains
  incomplete (`desktop/artifacts/logs/cargo-git-fetch-incomplete.log`).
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
- **Windows x64:** **BLOCKED** — `cargo check --target x86_64-pc-windows-msvc` fails
  `E0463` missing `core`/`std`, rc 101; no rustup
  (`desktop/artifacts/platform/windows-x64-check.log`).
- **Gates:** desktop tests 7/7, clippy `-D warnings` (`--no-deps`), fmt, headless gate,
  pin; minimal tests 150 passed / 6 ignored and clippy pass
  (`desktop/artifacts/logs/final-gates.log`).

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
