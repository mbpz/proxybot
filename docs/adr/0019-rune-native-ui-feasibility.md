# 0019. Native desktop UI feasibility: Rune spike (PB2-D0 / MIN-32)

- **Status:** Proposed — **Conditional-Go** for a bounded follow-up only; **not accepted for
  shipping**. This is neither unconditional Go nor No-Go.
- **Date:** 2026-12-26
- **Related:** MIN-32, PB2-D0, ADR-0004, ADR-0006, ADR-0012, ADR-0014

## Context

ProxyBot's shipping application remains `minimal/` (Rust CLI + embedded local web UI,
macOS and Windows x64; Gateway Beta macOS-only). A question was raised whether a native
Rust desktop client is feasible for a future Desktop product line without committing to a
large rewrite or replacing the Lite release line.

MIN-32 asked for a minimal, disposable spike using [`anomalyco/rune`](https://github.com/anomalyco/rune)
to test the hard UI questions: Chinese rendering, editable multiline input and IME,
copy/paste, large virtualized lists, theme switching, a long-lived Tokio event bridge
with bounded queue/cancellation/clean exit, GPU/software fallback observation, stable
headless artifacts, and real macOS/Windows validation. Constraints: do not modify
`main`, Linear, releases or `minimal/`; do not put Rune in `minimal/`; do not change
system proxy/pf/forwarding/launchd/keychain/CA state; do not default-switch to egui; do
not present headless or scripted results as real-device/IME validation.

Pinned upstream: `anomalyco/rune` commit
`fe9b5cfd5409a32d66958d3ecad4645197ae2c75` (2026-12-23), MIT; 39-crate active closure
under features `full-runtime`, `headless`, `tooling`, `text-edit`, `text-full`,
`virtual-list`, `png`, `json`, `cpu-boot`, `a11y-tree`, `metal-backend`. No upstream
patches, no active `psychoscript` companion.

## Decision

1. **Conditional-Go for a bounded Rune follow-up.** The evidence is sufficient to
   continue a small, isolated `RuneUi` adapter/prototype and to define the remaining
   gates. It is **not** a production Go and does not authorize replacing the web UI,
   changing the Lite release line, or adding Rune to `minimal/`.
2. **Isolation and adapter boundary.** Any future Rune code stays in a separate Desktop
   crate behind a `RuneUi` adapter boundary (`RuneUi` owns rendering, input/IME/clipboard
   host hooks, event loop, headless tooling and packaging). Core capture/persistence/
   gateway logic must not depend on Rune types (`El`, `Cx`, `Runtime`, `AppSpec`, etc.).
   The existing CLI/Web UI path remains the shipping contract until a later accepted ADR.
3. **No egui default switch.** egui is not adopted here. If the Rune track fails a gate
   below, stop and write a follow-up ADR choosing between the existing embedded Web UI
   shell and a separately evaluated native toolkit; do not silently swap UI frameworks.
4. **Pin and upgrade policy.** Pin only immutable commits (never `dev`/branches/tags).
   Update `desktop/Cargo.git.toml`, `desktop/rune-pin.json` (rev/date/features/closure/
   hashes/licenses), `desktop/src/main.rs` (`RUNE_REV`) and the lock together; regenerate
   `Cargo.lock` from the git manifest in a network-capable environment; rerun
   `desktop/scripts/check_rune_pin.py`, tests, clippy, fmt, headless gate and macOS/
   Windows validation. Companion crates such as `psychoscript` require their own pinned
   rev and only enter if selected features activate them. Rune never enters `minimal/`.
5. **Platform boundary.** The spike is verified on macOS arm64 with a debug binary using
   Homebrew rustc 1.100.1 (Rune's `rust-toolchain.toml` says 1.99.1; no rustup here).
   Windows x64 is **BLOCKED** in this environment (no Windows target std/core; Windows
   Rune sources not in the macOS sparse closure), and no Windows run occurred. Linux,
   mobile, release performance, real OS IME, real system clipboard, Developer ID
   signing/notarization, `rune bundle`/`rune-mac`, and a11y acceptance are not claimed.
6. **License boundary.** Rune is MIT; bundled Inter and IBM Plex Mono are SIL OFL 1.1;
   `rune-a11y` and `rune-svg` carry their own notices; Tokio is MIT. Productization must
   bundle full notices and pass the repository license/supply-chain gate over the final
   transitive graph; the spike inventory is not distribution clearance.

### RuneUi adapter fallback conditions

Stop the Rune track and return to the existing embedded Web UI (or evaluate another
native toolkit only via a new ADR) if any of these occur before productization:

- the immutable git pin cannot be fetched and built reproducibly in CI from
  `Cargo.git.toml` + locked `Cargo.lock` without local sparse placeholders or ad-hoc
  environment workarounds;
- Windows x64 does not compile and pass a real-window scripted smoke;
- real OS IME preedit/commit, real system clipboard, focus/selection, resize or
  accessibility behavior regresses or needs unmaintainable host-specific hacks;
- release-build cold start, idle CPU/RSS, virtual-list scroll or binary/packaging size
  misses an agreed budget after measurement (debug numbers are not acceptable);
- Developer ID signing/notarization or a supported `rune bundle`/installer flow cannot be
  reproduced;
- Rune API churn/upstream risk or bundled-asset licensing cannot be maintained under the
  pin-upgrade policy;
- the adapter leaks Rune types/event-loop coupling into core logic or forces changes to
  `minimal/`.

## Evidence

All paths are relative to the repository root; detail and caveats are in
[`desktop/README.md`](../../desktop/README.md).

- **Pin:** `python3 -I desktop/scripts/check_rune_pin.py` → 39 active crates, 101 key
  Rune file hashes matching pinned git blobs, exact rev/features in
  `desktop/Cargo.git.toml`, `Cargo.lock` path lock, no Rune in `minimal/`
  (`desktop/artifacts/logs/pin-check.log`, `desktop/rune-pin.json`).
  Local pinned-source build **verified**; full Cargo git fetch **not completed** on the
  slow network (interrupted around 8.4 MB; `desktop/artifacts/logs/cargo-git-fetch-incomplete.log`).
- **Headless:** deterministic debug PNG + tree (`desktop/artifacts/headless-light-gpu.png`,
  `headless-light-tree.json`, `logs/headless-determinism.log`); scripted Chinese typing,
  theme switch and virtual-list wheel (`headless-script-dark.png`,
  `headless-script-dark-tree.json`); semantic gate passes
  (`desktop/scripts/headless-gate.sh`, `logs/headless-gate.log`); CPU-vs-GPU snapshot
  drift 64/662,400 pixels, max 1 (`desktop/artifacts/cpu-boot/`).
- **Large list:** 10,000-row `virtual_rows`; scroll benchmark mounted ~33 rows and ran 77
  animating frames in debug at p95 15.9 ms (1/87 post-first frames over 16.67 ms budget —
  a release-measurement gate, not a pass).
- **Runtime tests:** 6 headless tests pass (`cargo test --manifest-path desktop/Cargo.toml`):
  rendering/Chinese, IME preedit/commit + theme, copy + clipboard-read paste paths,
  virtual-row scroll/windowing, Tokio delivery + clean drop stop, bounded-queue drop
  accounting when polling is paused.
- **Real macOS window (debug):** CoreGraphics found the on-screen `ProxyBot Rune Spike`
  window; default, `--window-script` and `RUNE_CPU_FIRST=only` runs exited 0 with
  `tasks_stopped=true` (`desktop/artifacts/real-window/window-*.png`,
  `status-*.json`); debug idle run showed ~197 MiB max RSS and non-idle redraw cost
  (heartbeat 4 Hz + debug build), so release thresholds remain open.
- **Bundle dry-run (debug):** ad-hoc signed bundle verifies (`codesign_verify_rc=0`),
  `TeamIdentifier=not set`, `spctl --assess` rejected (`rc=3`), bundled launch rc 0
  (`desktop/artifacts/bundle-dry-run/`). Rune's `scripts/mac-app` installer was not run
  because it targets `~/Applications` and depends on an unfetched module/git bundle flow.
- **Windows x64:** **BLOCKED** — `cargo check --target x86_64-pc-windows-msvc` fails
  `E0463` missing `core`/`std`; no rustup target installed
  (`desktop/artifacts/platform/windows-x64-check.log`). Compile is not claimed; real run
  not attempted.

## Consequences

- Positive: the spike shows Rune can render Chinese, edit multiline text with an IME
  bridge, handle copy/paste request plumbing, virtualize 10k rows, theme-switch, run a
  cancellable bounded Tokio bridge, produce deterministic headless PNG/tree/script
  artifacts, and open a real macOS window with CPU fallback and ad-hoc bundle dry-run.
- Negative/open: Rune is an early git-only dependency with slow/full git fetch risk,
  pre-1.0 API/tooling churn, missing Windows validation, unresolved real IME/system
  clipboard/a11y/signing gates, and only debug performance evidence. These are explicit
  conditional gates, not silently accepted risks.
- The repository remains unchanged in its shipping product: `minimal/` is untouched and
  no Rune dependency or generated binary is committed.
