# ProxyBot native desktop spike (MIN-32 + MIN-43 + MIN-47)

**Status: Conditional-Go for D1 only — D3 is held; not integrated, not production.**

This directory is the disposable ProxyBot PB2-D0 Rune feasibility spike, tightened by
MIN-43 after independent review. It is isolated from `minimal/`: no Rune dependency,
source or build flag enters the shipping Lite CLI; nothing here changes system proxy,
pf, forwarding, LaunchDaemons, Keychain or CA state.

The single decision record is
[ADR-0019](../docs/adr/0019-rune-native-ui-feasibility.md). This README is the single
spike README, `rune-pin.json` is the single pin manifest, `scripts/check_rune_pin.py`
is the single pin checker, `THIRD_PARTY_NOTICES.md` + `licenses/` are the single
license record, and `artifacts/` is the single evidence set.

## Decision: conditional-go for D1, hold D3

**Conditional-Go for D1 only** (bounded `RuneUi` adapter discovery/prototype);
**hold D3** (production native desktop investment) until the gates below are closed.
No claim of D3 readiness is supported. Do not silently switch to egui; a fallback
choice needs its own ADR.

Supported by current evidence:

- pinned Rune builds on macOS arm64 **without** environment overrides (restored
  `crates/rune-preview/build.rs` from the pinned commit; full 39-crate closure blob
  check passes: 7,594 pinned git blobs);
- Chinese rendering, multiline editing, runtime IME preedit/commit, copy/paste request
  plumbing, a synthetic real-window host clipboard round trip (48 → 152 bytes),
  10,000-row `virtual_rows` with only the visible window mounted, light/dark theme,
  bounded Tokio bridge with cancellation/clean-join accounting, and GPU/CPU snapshot
  parity;
- **real-window exit evidence through the hook, not task self-timers**: auto-exit and
  scripted Quit-button both call `tx.quit()`, which runs `App::on_quit` (and
  `App::on_close` with the same idempotent cleanup) to explicitly cancel and join the
  Tokio task, then write final status with `tasks_started=1`, `tasks_stopped=true`,
  `bridge_closed=true`, `bridge_running=false`, `bridge_joined=true`,
  `quit_cleanup_count=1`, `phase="stopped"`;
- genuinely idle debug measurements with `PB2_SPIKE_HEARTBEAT_MS=0` (no heartbeat, no
  status-file redraws): 8 s and 16 s runs show zero produced/received events and flat
  CPU/RSS;
- **D1 hard gate clean git-source build — PASS (MIN-47):** the committed manifest is
  the fixed `git = "https://github.com/anomalyco/rune"` + `rev = fe9b5cfd…` form and
  `desktop/Cargo.lock` is its generated git+https lock (50 Rune git packages). In an
  isolated `CARGO_HOME` + target, `cargo generate-lockfile` (37.94 s),
  `cargo check --locked` (30.09 s) and `cargo test --locked` (7/7) passed with
  `RUNE_BUILD_REV`/`RUNE_DYLIB_ABI_FINGERPRINT` unset; the real
  `rune-preview/build.rs` emitted `RUNE_BUILD_REV=fe9b5cfd…` and
  `RUNE_DYLIB_ABI_FINGERPRINT=hot-disabled` (not `local-spike-fixture`). Reproduce with
  `desktop/scripts/git-source-gate.sh`; see
  `../docs/status/2026-12-27-min47-rune-git-source-windows-gate.md`.
- **Windows x64 compile precheck — PASS (MIN-47):** an isolated rustup 1.100.1 with
  `x86_64-pc-windows-msvc` compiled the clean git-source desktop crate (25.00 s, incl.
  `rune-win32`/`rune-win-com`/`rune-window`) and `crates/proxybot-core`; see
  `desktop/scripts/windows-target-gate.sh` and the MIN-47 report. This is compile-only,
  not a Windows runtime or real-window claim.
- deterministic headless PNG + JSON tree + scripted interaction gate.

Gate status after MIN-47 (2026-12-27):

1. **Clean git-source build — PASS (MIN-47):** see the evidence bullet above; the D1
   hard gate is closed.
2. **Release performance:** all measurements below are **debug** builds. Release cold
   start, idle CPU/RSS, virtual-list scroll budget and binary/packaging size have not
   been measured; hold D3 until measured against an agreed budget.
3. **Windows x64 real runtime:** compile precheck **PASS** (MIN-47, isolated rustup
   1.100.1 + `x86_64-pc-windows-msvc`); there is still no Windows real-window/scripted
   smoke, packaging or runtime evidence, so D3 holds.
4. **Real host interaction:** real OS IME candidate/preedit/commit, physical
   Cmd/Ctrl+C/V/X/A and selection, accessibility/VoiceOver, resize/minimize/multi-monitor
   remain manual gates. The clipboard evidence is a synthetic scripted host
   pasteboard round trip, not human interaction and not OS IME.
5. **Packaging/signing:** only a manual debug `.app` dry-run with ad-hoc signing;
   `spctl --assess` rejects (expected), there is no Developer ID signature or
   notarization, and `rune bundle`/`rune-mac`/`scripts/mac-app` live install was not run.
6. **Supply chain:** six Rune/asset license/notice texts are copied and verified, but
   the full transitive dependency/license gate is still required before shipping; the
   pinned toolchain is Rune's 1.99.1 while the D0 measurements used Homebrew
   rustc/cargo 1.100.1 and the MIN-47 gate used isolated rustup rustc/cargo 1.100.1.
7. **Long-lived production behavior:** soak/memory growth, multiple windows, native menu
   integration and Rune API churn remain unverified.

## MIN-43 review remediation map

| Review item | Fix on this branch | Evidence |
| --- | --- | --- |
| HIGH: real exit / bridge join | Auto-exit moved out of the Tokio task to a detached waker thread + poll `tx.quit()`; `App::on_quit` and `App::on_close` call idempotent `quit_cleanup` that explicitly cancels + joins the task and writes final status; quit button uses the same path; headless Drop cancellation test retained and a quit-hook test added | `src/main.rs`, `artifacts/real-window/status-heartbeat-smoke.json`, `status-quit-button.json`, `status-window-clipboard.json`, `status-cpu-first-only.json`, `logs/final-gates.log` |
| Restore real `rune-preview/build.rs`; remove env workaround | Pinned `crates/rune-preview/build.rs` restored from commit (blob `a47f815…`); full build/test runs with `RUNE_BUILD_REV` and `RUNE_DYLIB_ABI_FINGERPRINT` unset | `scripts/check_rune_pin.py`, `rune-pin.json`, `logs/pin-check.log` |
| Stronger closure pin check | Replaced 101-file check with full 39-crate closure blob check: 7,594 pinned git blobs (manifests, `build.rs`, `src/**`, assets/shaders, root notices/licenses) plus 6 verbatim license copies; regenerated manifest | `scripts/check_rune_pin.py`, `rune-pin.json`, `logs/pin-check.log` |
| Genuine idle measurement | `PB2_SPIKE_HEARTBEAT_MS=0` disables heartbeats and periodic status redraws; separate 8 s and 16 s real-window runs recorded; old 4 Hz run renamed/classified as active/heartbeat smoke only | `artifacts/real-window/idle-8000-*`, `idle-16000-*`, `status-heartbeat-smoke.json` |
| System clipboard scope | Synthetic real-window host clipboard Copy→Paste round trip (`draft_bytes` 48→152, duplicated text) added; still explicitly not physical Cmd+C/V or OS IME | `scripts/window-clipboard-script.json`, `artifacts/real-window/status-window-clipboard.json`, `window-clipboard-dark.png` |
| Consolidation / cleanup | One ADR-0019, one README, one pin manifest/checker, one license set (`THIRD_PARTY_NOTICES.md` + `licenses/`), one regenerated evidence tree; stale artifacts and env/local-path workarounds removed; fixed URL+rev template kept in `Cargo.git.toml` | this tree; `git show --stat` |

## Pinned Rune source and verification

| Item | Value |
| --- | --- |
| Upstream | `https://github.com/anomalyco/rune` |
| Pinned commit | `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` |
| Commit date | `2026-12-23T18:24:07-05:00` |
| Features | `a11y-tree`, `cpu-boot`, `full-runtime`, `headless`, `json`, `metal-backend`, `png`, `text-edit`, `text-full`, `tooling`, `virtual-list` |
| Active closure | 39 crates on macOS (includes `rune-preview` pulled by `tooling`); the git-source lock resolves 50 Rune git packages incl. 11 target-only crates (`rune-win32`, `rune-win-com`, `rune-window`, …) |
| Pin evidence | 7,594 git blobs verified against the pinned cargo git checkout (clean tracked tree, HEAD = rev); 6 license/notice copies verified verbatim; 74 lock packages: one Rune, 50 Rune git packages at the pinned rev, 23 registry packages with checksums |
| Optional companion | `psychoscript` @ `8e22e3f360341c831c7483b6fa3589da310fd180` is inactive for these features and absent from `Cargo.lock` |

**Verified build path (MIN-47):** both `desktop/Cargo.toml` and the clean-copy copy
`desktop/Cargo.git.toml` carry the fixed `https://github.com/anomalyco/rune` git URL +
`rev = fe9b5cfd…` and identical features; `desktop/Cargo.lock` is the generated
git+https lock. The gate runs in an isolated `CARGO_HOME` + target:
`desktop/scripts/git-source-gate.sh` (it seeds only the crates.io registry cache and does
not copy `~/.cargo/git`); `cargo generate-lockfile -vv`, `cargo check --locked` and
`cargo test --locked` all passed with `RUNE_BUILD_REV` and `RUNE_DYLIB_ABI_FINGERPRINT`
unset. The real `crates/rune-preview/build.rs` from the git checkout emitted
`RUNE_BUILD_REV=fe9b5cfd…` and `RUNE_DYLIB_ABI_FINGERPRINT=hot-disabled` into the build
output — no `local-spike-fixture` or `/tmp` path dependency exists. The full git
checkout has real source/assets for all crates (no sparse placeholders). See
`../docs/status/evidence/min47/` and the
[MIN-47 report](../docs/status/2026-12-27-min47-rune-git-source-windows-gate.md).

The pin checker derives the source root from `--rune-src`, `$RUNE_SRC`, or auto-discovers
the pinned checkout under `$CARGO_HOME/git/checkouts/rune-*/*` whose HEAD equals the pin.
It verifies the 7,594-blob macOS closure, licenses, manifests, and the git-source lock
shape (50 Rune git packages; no `/tmp` path; registry checksums):

```bash
python3 -I desktop/scripts/check_rune_pin.py --rune-src "$RUNE_SRC"
# or with CARGO_HOME pointing at the checkout/cargo cache, auto-discovery works:
python3 -I desktop/scripts/check_rune_pin.py
```

Pin upgrade policy: pin only immutable 40-character commits (never `dev`/branches/tags);
update `Cargo.toml`, `Cargo.git.toml`, `Cargo.lock`, `rune-pin.json`, and
`src/main.rs` (`RUNE_REV`) together; regenerate the git-source lock in an isolated env
and run `desktop/scripts/git-source-gate.sh`; regenerate `rune-pin.json` with `--write`;
verify all closure blobs + license copies; rerun tests/clippy/fmt/headless gate and
macOS + Windows compile validation; never add Rune to `minimal/`. Any companion crate
such as `psychoscript` needs its own immutable pin and is added only if a selected
feature activates it.

## Licenses and assets

See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and the verified copies in
[`licenses/`](licenses/): Rune MIT (`RUNE-LICENSE.txt`), root Rune notices
(`RUNE-THIRD_PARTY_NOTICES.md`), Inter OFL 1.1, IBM Plex Mono OFL 1.1, `rune-a11y`
notices, `rune-svg` BSD-3-Clause. Tokio is MIT (crates.io). The selected features do
not activate Rune's optional math/kit/media/spellcheck assets; re-audit if enabled.
Transitive crates.io licenses are locked but not individually audited here; shipping
still requires the repository supply-chain/license gate and full notice bundling.

## What the spike does

- **Chinese rendering:** bundled Inter/IBM Plex plus runtime fallback; headless tree and
  real-window screenshots show Chinese (no tofu observed).
- **Editable multiline input:** `text_input` + `TextEdit`, `.return_inserts_newline(true)`,
  `.min_h(105)`, `.color(t.text)`, `.on_edit`; headless IME `Preedit` then `Commit` test.
- **Copy/paste:** explicit copy button (`Tx::copy`) and paste button (`Tx::read_clipboard`
  callback inserting into `TextEdit`), plus focused-field native shortcuts. Synthetic
  real-window host clipboard round trip is verified; physical Cmd+C/V is manual.
- **Large list:** `El::virtual_rows` with 10,000 rows @ 30 pt in a bounded scroll
  viewport/growth stack; only the visible window is mounted (~23 rows at top, 32–33
  during scroll).
- **Theme:** light/dark semantic `tok::theme` toggle.
- **Tokio bridge:** dedicated runtime/task, bounded `tokio::sync::mpsc` capacity 8,
  poll drains at most 4, `try_send` full drops counted, `oneshot` cancellation, explicit
  `shutdown()` waits up to 2 s for join; `Drop` also cancels/joins for headless tests.
  Default heartbeat 250 ms; `PB2_SPIKE_HEARTBEAT_MS=0` disables heartbeats so idle
  windows neither animate nor write status files periodically.
- **Exit lifecycle:** auto-exit (`PB2_SPIKE_EXIT_AFTER_MS`) is a detached std timer that
  only wakes the UI; `poll` calls `tx.quit()`; the Quit button calls `tx.quit()`;
  `App::on_quit` (and `on_close`) runs idempotent `quit_cleanup` to cancel/join the task
  and write the final status file. No exit is generated inside the Tokio task.
- **Status file:** `PB2_SPIKE_STATUS_FILE` writes atomically (`phase`, `dark`,
  `draft_bytes`/`draft_text`, `event_count`, `last_event`, `bridge_closed`,
  `bridge_running`, `bridge_joined`, `quit_cleanup_count`, `produced`, `dropped_full`,
  `received`, `tasks_started`, `tasks_stopped`, `setup_ms`, `first_poll_ms`,
  `heartbeat_ms`, `auto_exit_ms`, `uptime_ms`, CPU-first/GPU env hints).
- **Render modes:** GPU snapshot vs `--cpu-boot` CPU painter; real window with
  `RUNE_CPU_FIRST=only`.

## Build and run

Use the repository checkout root (no absolute user path is required):

```bash
# Optional only for crates.io dependency downloads in a slow network:
# export HTTPS_PROXY=http://127.0.0.1:7897 HTTP_PROXY=http://127.0.0.1:7897
export CARGO_TARGET_DIR=/tmp/pb2-d0a-target CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
unset RUNE_BUILD_REV RUNE_DYLIB_ABI_FINGERPRINT RUNE_TRACK_GIT_HEAD 2>/dev/null || true

cargo test --locked --manifest-path desktop/Cargo.toml
cargo build --locked --manifest-path desktop/Cargo.toml
```

`desktop/Cargo.toml` now uses the pinned git URL+rev; the first build fetches Rune into
`$CARGO_HOME` (network needed). For a reproducible isolated verification use
`desktop/scripts/git-source-gate.sh` (see MIN-47) and keep the two `RUNE_*` override
variables unset; the real `rune-preview/build.rs` supplies the revision/fingerprint.

### Real-window commands

```bash
BIN=/tmp/pb2-d0a-target/debug/proxybot-desktop-spike

# 1) Active/heartbeat smoke only (250 ms heartbeats, 3 s auto-exit)
PB2_SPIKE_EXIT_AFTER_MS=3000 \
PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/status-heartbeat-smoke.json \
"$BIN"

# 2) Synthetic host clipboard Copy -> Paste round trip (scripted; overwrites the
#    system clipboard with synthetic draft text; not physical Cmd+C/V or OS IME)
PB2_SPIKE_EXIT_AFTER_MS=8000 \
PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/status-window-clipboard.json \
"$BIN" --window-script desktop/scripts/window-clipboard-script.json

# 3) Scripted Quit button (no auto-exit; exits through the same on_quit hook)
PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/status-quit-button.json \
"$BIN" --window-script desktop/scripts/window-quit-script.json

# 4) CPU-only real window
RUNE_CPU_FIRST=only PB2_SPIKE_EXIT_AFTER_MS=4000 \
PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/status-cpu-first-only.json \
"$BIN"

# 5) Genuine idle (heartbeat disabled, no periodic status redraws)
/usr/bin/time -l env PB2_SPIKE_HEARTBEAT_MS=0 PB2_SPIKE_EXIT_AFTER_MS=8000 \
  PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/idle-8000-status.json "$BIN"
/usr/bin/time -l env PB2_SPIKE_HEARTBEAT_MS=0 PB2_SPIKE_EXIT_AFTER_MS=16000 \
  PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/idle-16000-status.json "$BIN"
```

On macOS the on-screen window is detected by CoreGraphics as owner
`proxybot-desktop-spike`, name `ProxyBot Rune Spike`, logical 920×720 points; screenshots
in `artifacts/real-window/` were captured with `screencapture -x -l <windowid>`.

### Manual checks that remain UNVERIFIED

1. Real OS IME (macOS Pinyin/Japanese, Windows Microsoft Pinyin): preedit, candidates,
   commit, newline, undo/redo, focus ring.
2. Physical keyboard/mouse copy/paste (`Cmd/Ctrl+C/X/V/A`, `Shift+Insert`), drag-select,
   context menus, rich/image clipboard owners. (Scripted host clipboard round trip is
   synthetic.)
3. Accessibility/VoiceOver, resize, minimize/restore, multi-monitor, native menu/tray.
4. Developer ID signing, notarization, Gatekeeper acceptance and full `rune bundle` /
   `rune-mac` / `scripts/mac-app` packaging flow.

### Headless commands and gate

```bash
BIN=/tmp/pb2-d0a-target/debug/proxybot-desktop-spike
"$BIN" --snap desktop/artifacts/headless-light-gpu.png \
  --tree desktop/artifacts/headless-light-tree.json \
  --size 920x720 --scale 1 --theme light --at 0.6
"$BIN" --script desktop/scripts/headless-script.json \
  --snap desktop/artifacts/headless-script-dark.png \
  --tree desktop/artifacts/headless-script-dark-tree.json \
  --size 920x720 --scale 1 --theme light --at 1.6 --settle
"$BIN" --snap desktop/artifacts/headless-light-gpu.png \
  --cpu-boot desktop/artifacts/cpu-boot \
  --tree desktop/artifacts/headless-light-tree.json \
  --size 920x720 --scale 1 --theme light --at 0.6
desktop/scripts/headless-gate.sh "$BIN" /tmp/pb2-headless-gate-out
```

### Bundle dry-run

```bash
desktop/scripts/bundle-dry-run.sh "$BIN" desktop/artifacts/bundle-dry-run
```

Builds a throwaway `.app` under `$TMPDIR`, ad-hoc signs with `codesign --force --sign -`,
verifies, runs `spctl --assess`, launches the bundled executable with auto-exit, and
writes signing/inventory/status logs. It never writes `~/Applications` or keychains.
Rune's `scripts/mac-app` reference was inspected but not run: it installs into
`~/Applications` with live replace/rollback/LaunchServices and depends on an unfetched
module; no full `rune bundle`/`rune-mac` validation is claimed.

## Measured evidence (debug build only)

Environment: macOS arm64 (Apple M4, 16 GB, macOS 27.3.1), Homebrew rustc/cargo 1.100.1
for the D0 measurements (Rune `rust-toolchain.toml` says 1.99.1; no rustup on the host
at D0 time), debug binary, no RUNE env overrides. MIN-47 separately used an isolated
rustup 1.100.1 for the Windows target and its own evidence under
`docs/status/evidence/min47/`. No release profile was built or measured. Logs are in
`desktop/artifacts/logs/`; evidence file hashes are listed in
`desktop/artifacts/MANIFEST.sha256`.

| Area | Result | Evidence |
| --- | --- | --- |
| Headless light snapshot | 37 frames; GPU init 9.0 ms; first frame 81.65 ms; CPU mean 0.183 ms, p50 0.027, p95 0.134; 0/36 over budget; 667 instances; 64 layout nodes, 660 glyphs; tree warnings `[]`; 23 mounted rows; Chinese present | `headless-light-gpu.png`, `headless-light-tree.json`, `logs/headless-light.log` |
| Determinism | Same PNG SHA-256 `234308fd…` and tree SHA-256 `4b0828e4…` on two identical runs | `logs/headless-determinism.log` |
| Headless scripted interaction | 97 frames; first frame 71.29 ms; CPU mean 1.569 ms, p50 0.765, p95 8.768; 0/96 over budget; 27 animating/69 rest; rows 30–61 visible; Chinese script text in tree; warnings `[]` | `headless-script-dark.png`, `headless-script-dark-tree.json`, `logs/headless-script.log` |
| Large-list scroll bench (80 wheel events) | 88 frames; first frame 71.49 ms; CPU mean 7.417 ms, p50 7.804, p95 13.782; 1/87 post-first frames over 16.67 ms (p99 19.599); 77 animating; mounted rows 790–822 (33 of 10,000) | `scroll-bench.png`, `scroll-bench-tree.json`, `logs/scroll-bench.log` |
| CPU vs GPU snapshot | Same-frame 920×720: 64 of 662,400 pixels differ, none by >2 (max 1); 667 instances | `cpu-boot/cpu.png`, `cpu-boot/gpu.png`, `cpu-boot/frames.jsonl`, `logs/cpu-boot.log` |
| Real window active/heartbeat smoke | 250 ms heartbeats, 3 s auto-exit; produced 12 / received 11 / dropped 0; phase stopped, cleanup 1, joined true, closed true, running false, tasks started 1/stopped true; setup 40 ms / first poll 82 ms | `real-window/window-heartbeat-smoke.png`, `status-heartbeat-smoke.json` |
| Real window synthetic clipboard round trip | `--window-script` copies draft to host pasteboard, pastes back: 48 → 152 bytes with duplicated text; dark=true; auto-exit 8 s; produced 32/received 31; hook fields all true/stopped; script done 4.28 s | `real-window/window-clipboard-dark.png`, `status-window-clipboard.json`, `logs/real-window-clipboard.log` |
| Real window Quit button | Script taps theme then Quit button (no auto-exit); exit 0; `last_event="quit button"`, phase stopped, cleanup 1, joined true, closed true, running false, tasks started 1/stopped true; script done 0.88 s | `real-window/status-quit-button.json`, `logs/real-window-quit-button.log` |
| Real window CPU-first only | `RUNE_CPU_FIRST=only`, 4 s auto-exit; window captured; hook fields true/stopped; `rune_cpu_first="only"` | `real-window/window-cpu-first-only.png`, `status-cpu-first-only.json` |
| Genuine idle 8 s (`PB2_SPIKE_HEARTBEAT_MS=0`) | 8.15 s real; user 0.23 s + sys 0.05 s; max RSS 204,111,872 B (~194.7 MiB); produced 0, received 0, event_count 0; hook fields true/stopped; setup 69 ms / first poll 111 ms | `real-window/idle-8000-status.json`, `idle-8000-time.log` |
| Genuine idle 16 s (`PB2_SPIKE_HEARTBEAT_MS=0`) | 16.10 s real; user 0.23 s + sys 0.06 s; max RSS 204,210,176 B (~194.8 MiB); produced 0, received 0, event_count 0; hook fields true/stopped. Marginal over 8 s: +7.95 s wall, +0.01 s CPU (0.01 s timer granularity ≈0.13% of one core), +98,304 B max RSS | `real-window/idle-16000-status.json`, `idle-16000-time.log` |
| Bundle dry-run (debug) | Ad-hoc signed; `codesign --verify --deep --strict` rc 0; designated requirement satisfied; `TeamIdentifier=not set`; `spctl --assess` rejected rc 3; bundled launch rc 0; hook fields true/stopped; setup 89 ms / first poll 138 ms | `bundle-dry-run/signing.txt`, `inventory.txt`, `launch.log`, `status.json` |
| Windows x64 compile (MIN-47) | **PASS**: isolated rustup 1.100.1 + `x86_64-pc-windows-msvc`; clean git-source `cargo check --target x86_64-pc-windows-msvc` for desktop (25.00 s, incl. `rune-win32` / `rune-win-com`) and `crates/proxybot-core`; compile-only, no Windows runtime/window claim | `../docs/status/evidence/min47/windows-check-desktop.log`, `windows-check-core.log` |
| Pin check | 7,594 pinned blobs, 39 blob-verified macOS crates, 6 license copies, 74 lock packages (50 Rune git packages at the pinned rev), Lite `minimal/` clean | `../docs/status/evidence/min47/pin-check.log`, `rune-pin.json` |
| Headless regression gate | Passed (light + scripted dark semantic tree assertions) | `logs/headless-gate.log` |
| Gates | desktop tests 7/7, clippy `-D warnings` (`--no-deps`), fmt, headless gate, pin; minimal tests 150 passed/6 ignored and clippy pass; **MIN-47 clean git-source build + Windows x64 compile gate PASS** | `logs/final-gates.log`, `../docs/status/evidence/min47/` |

Notes: debug timings are not production numbers; the 250 ms heartbeat run is an
active/heartbeat smoke, not idle. The idle runs disable heartbeats and only write status
at setup, first poll, auto-exit and final quit hook. Synthetic clipboard input
overwrites the host pasteboard with the draft text and does not validate physical
keyboard shortcuts or a human IME. `RUNE_CPU_FIRST` is an environment hint recorded in
status, not GPU-adapter introspection.

## Headless regression gate assessment

**Usable as a future UI regression gate with caveats.** Two identical headless runs
produced byte-identical PNG and tree JSON; the tree exposes keyed controls, roles,
labels, text, mounted virtual-row keys and scripted state changes without a display.
Use:

1. Rust Runtime tests (7) for interaction semantics: rendering/tree, IME preedit/commit
   + theme, copy/clipboard-read paste plumbing, virtual-row window/scroll, Tokio event
   delivery + Drop cancellation, bounded queue drops, and explicit quit-hook
   cancel/join.
2. `desktop/scripts/headless-gate.sh` for light + scripted-dark keyed tree assertions
   and PNG existence.
3. Tolerant/normalized PNG visual review, not pixel-perfect hard equality across
   Rune/OS/font/GPU versions.

It does not replace real-window OS IME/system-clipboard/accessibility/resize/signing
checks.

## Not claimed

No production integration, no Lite release-line change, no `minimal/` code change;
Windows x64 **compile check only** (no Windows runtime/real-window smoke); no
Linux/mobile; no real OS IME; no physical Cmd+C/V or rich/image clipboard; no
screen-reader acceptance; no full `rune bundle`/`rune-mac`/live installer; no Developer
ID signing/notarization/Gatekeeper acceptance; no release-build performance. The D1
clean git-source gate passed in MIN-47; D3 still holds.
