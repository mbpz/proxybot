# ProxyBot native desktop spike (MIN-32 / PB2-D0)

**Status: Conditional-Go — bounded follow-up only; not integrated, not production.**

This directory is a disposable feasibility probe for a native Rust desktop UI using
[`anomalyco/rune`](https://github.com/anomalyco/rune). It is deliberately isolated from
`minimal/`: no Rune dependency, source, or build flag enters the shipping Lite CLI, and
nothing in this spike changes system proxy, pf, forwarding, LaunchDaemons, Keychain,
or CA state.

The decision and its gates are recorded in
[ADR-0019](../docs/adr/0019-rune-native-ui-feasibility.md).

## Verdict

**Conditional-Go** for a bounded next-stage `RuneUi` adapter/prototype; **not Go** for a
production desktop replacement and **not No-Go** on the evidence gathered here.

- **Supported by evidence:** real compilation of 39 pinned Rune crates on macOS arm64;
  Chinese text rendering; multiline `TextEdit`; runtime IME preedit/commit; copy/paste
  request plumbing; `virtual_rows` with 10,000 rows; light/dark theme; Tokio event bridge
  with a bounded queue, drop accounting, cancellation and clean task stop; deterministic
  headless PNG + JSON element tree + scripted input; CPU-vs-GPU snapshot parity; and a
  real macOS window with scripted Chinese text, theme switch and virtual-list scroll.
- **Not yet proved (gates before any productization):**
  - full `cargo fetch` of the immutable Rune git commit in CI (the direct proxy fetch was
    interrupted at about 8.4 MB incomplete);
  - release-build startup, idle CPU, RSS and scroll performance;
  - Windows x64 compile and real-window run (blocked here: no Rust Windows target std);
  - real OS IME composition and real system clipboard on macOS and Windows;
  - Developer ID signing, notarization, `rune bundle`/`rune-mac` packaging;
  - a11y review, dependency/license/NOTICE gate for the full transitive graph, and
    long-lived soak/memory behavior;
  - testing with Rune's pinned toolchain (`rust-toolchain.toml` says 1.99.1; this host used
    Homebrew rustc/cargo 1.100.1 without rustup).

## Rune pin and reproducible verification

| Item | Value |
| --- | --- |
| Upstream | `https://github.com/anomalyco/rune` |
| Pinned commit | `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` |
| Commit date | `2026-12-23T18:24:07-05:00` (`2026-12-23T23:24:07Z`) |
| Selected features | `full-runtime`, `headless`, `tooling`, `text-edit`, `text-full`, `virtual-list`, `png`, `json`, `cpu-boot`, `a11y-tree`, `metal-backend` |
| Active closure | 39 crates (including `rune-preview` pulled by `tooling`) |
| Optional companion | `psychoscript` @ `8e22e3f360341c831c7483b6fa3589da310fd180` is not activated by these features and is not in `Cargo.lock` |
| Upstream patch list | empty at this rev (the app does not patch crates.io) |

**What is verified locally**

- `/tmp/rune-research` `FETCH_HEAD` is exactly the pinned commit.
- `desktop/rune-pin.json` records 101 key file SHA-256 hashes (root manifests/licenses,
  all 39 active crate manifests and source targets, bundled fonts/license files,
  `rune-paint` shaders, a11y and SVG notices). Each matches both the file on disk and the
  pinned git blob.
- The local sparse checkout contains real source/assets for all 39 active crates; those
  crates compiled and ran in debug mode.
- Local-only empty placeholders were created outside the key hash set to let Cargo parse
  the sparse Rune workspace: 131 omitted example/test/bench targets and 59 non-active
  workspace member source targets. They are not compiled and are not claimed as verified
  source.

**What is not verified locally**

- `Cargo.toml` in this worktree is the verified **local-source** manifest using
  `rune = { path = "/tmp/rune-research/crates/rune", ... }`; `Cargo.lock` therefore resolves
  Rune as path packages.
- `desktop/Cargo.git.toml` is the commit-ready **immutable git template** with the same
  features and the exact upstream URL/rev. It could not be built locally because a direct
  Cargo git fetch through the local proxy did not finish (`logs/cargo-git-fetch-incomplete.log`;
  interrupted around 8.4 MB). Regenerate `Cargo.lock` from `Cargo.git.toml` in normal CI
  network conditions and rerun `check_rune_pin.py` before claiming a git-source build.
- Rune's `rust-toolchain.toml` pins `1.99.1`; local builds used Homebrew `rustc 1.100.1`
  without `rustup`.

Run the repeatable pin check (no network needed once the pinned sparse source exists):

```bash
python3 -I desktop/scripts/check_rune_pin.py --rune-src /tmp/rune-research
```

It checks local `FETCH_HEAD`, key file hashes against recorded hashes and pinned git
blobs, active crate presence, feature agreement, the exact git URL/rev in
`Cargo.git.toml`, the commit-ready/local path distinction, `Cargo.lock` path resolution,
absence of duplicate Rune copies, inactive `psychoscript`, and that `minimal/` has no
Rune dependency.

### Pin upgrade policy

1. Pin only an immutable 40-character commit; never track `dev`, a branch, or a moving tag.
2. Update `desktop/src/main.rs` (`RUNE_REV`), `desktop/Cargo.git.toml`, and
   `desktop/rune-pin.json` (rev, date, features, active closure, key file hashes,
   licenses) together.
3. Regenerate `Cargo.lock` from `Cargo.git.toml` in an environment with working network,
   then verify the local-source manifest path too.
4. Run `check_rune_pin.py`, `cargo test`, `cargo clippy --no-deps -- -D warnings`,
   `cargo fmt --check`, the headless gate, and macOS + Windows validation.
5. Re-review and update `THIRD_PARTY_NOTICES.md` and notices for any new/changed
   bundled fonts, shaders, cursor bitmaps or companion crates. Companion crates (for
   example `psychoscript`) must be pinned by their own immutable rev and only added if a
   selected feature activates them.
6. Never add Rune to `minimal/` or the Lite release line; a productization proposal needs
   an accepted ADR and a separate crate boundary.

## Licenses and assets

See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the pinned Rune MIT license,
Inter and IBM Plex Mono (SIL OFL 1.1), `rune-a11y` notices, `rune-svg` BSD-3-Clause,
root Rune third-party notices, and Tokio (MIT). License texts remain in the pinned
source and their hashes are in `desktop/rune-pin.json`. No generated binaries, captured
traffic, CAs, or private keys are committed.

## What the spike does

- **Chinese rendering:** bundled Inter/IBM Plex plus runtime fallback render Chinese at
  the system scale; headless tree and real-window screenshots both show Chinese text
  (no tofu observed).
- **Editable multiline input:** `text_input` bound to `TextEdit`, `.return_inserts_newline(true)`,
  `.min_h(105)`, `.color(t.text)`, `.on_edit`; explicit IME bridge tested headlessly with
  `Ime::Preedit` then `Ime::Commit`.
- **Copy/paste:** explicit buttons call `Tx::copy` and `Tx::read_clipboard` (bounded
  runtime request paths tested headlessly); the focused field also uses Rune's native
  clipboard shortcuts. Real system clipboard and real OS IME remain manual gates below.
- **Large virtual list:** `El::virtual_rows` with 10,000 rows at 30 pt inside a bounded
  scroll viewport and growth stack; only the visible window (~12 rows at top, ~33 in the
  scroll benchmark) is mounted.
- **Theme switching:** light/dark semantic `tok::theme` with a button that updates state
  and recolors the whole surface.
- **Tokio event bridge:** a dedicated Tokio runtime/task generates heartbeats and sends
  through a bounded `tokio::sync::mpsc` channel (capacity 8). `poll` drains at most 4
  events per frame and returns `true` only on visible state change. `try_send` records
  bounded-queue drops instead of growing memory; a `oneshot` cancellation signal and
  `JoinHandle` are awaited with a 2 s timeout on `Drop`; a task-stopped flag is asserted
  in tests. `PB2_SPIKE_EXIT_AFTER_MS` exercises auto-exit, and `PB2_SPIKE_STATUS_FILE`
  writes observable JSON state when requested (automation-only I/O).
- **Render-mode observation:** default GPU snapshot versus `--cpu-boot` CPU painter, plus
  `RUNE_CPU_FIRST=only` real-window run.

## Build and run

```bash
cd /Users/doug/ai/system/proxybot/.agents/worktrees/claude-pb2-d0-rune-spike
export HTTPS_PROXY=http://127.0.0.1:7897 HTTP_PROXY=http://127.0.0.1:7897
export RUNE_BUILD_REV=fe9b5cfd5409a32d66958d3ecad4645197ae2c75
export RUNE_DYLIB_ABI_FINGERPRINT=local-spike-fixture
export CARGO_TARGET_DIR=/tmp/rune-spike-target
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0

cargo test --manifest-path desktop/Cargo.toml
cargo run --manifest-path desktop/Cargo.toml
```

`RUNE_BUILD_REV` and `RUNE_DYLIB_ABI_FINGERPRINT` are compile-time constants required by
Rune's `rune-preview` crate in this closure (normally set by Rune's own workspace/alias).
`RUNE_DYLIB_ABI_FINGERPRINT=local-spike-fixture` is a spike-only value, not a product ABI.

### Real-window launch and observable state

```bash
# Default (GPU-capable) real window; auto-exit after 3 s and write status JSON
PB2_SPIKE_EXIT_AFTER_MS=3000 \
PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/status-default.json \
/tmp/rune-spike-target/debug/proxybot-desktop-spike

# Real window driven by the same JSON script as headless (wall clock)
PB2_SPIKE_EXIT_AFTER_MS=4500 \
PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/status-window-script.json \
/tmp/rune-spike-target/debug/proxybot-desktop-spike \
  --window-script desktop/scripts/headless-script.json

# Software CPU-first real window
RUNE_CPU_FIRST=only PB2_SPIKE_EXIT_AFTER_MS=4000 \
PB2_SPIKE_STATUS_FILE=$PWD/desktop/artifacts/real-window/status-cpu-first-only.json \
/tmp/rune-spike-target/debug/proxybot-desktop-spike
```

On macOS the window is detectable with CoreGraphics (`owner=proxybot-desktop-spike`,
`name=ProxyBot Rune Spike`, `920x720` logical points). Status JSON reports:
`dark`, `draft_bytes`, `event_count`, `last_event`, `bridge_closed` / `tasks_stopped`,
`produced` / `dropped_full` / `received`, `setup_ms`, `first_poll_ms`, `bridge_tick_ms`,
and the configured `RUNE_CPU_FIRST`/`RUNE_GPU_BACKEND` environment hints (not an
introspection of the chosen GPU adapter).

### Manual checks that are NOT automated

These remain **unverified** in this spike and must be done by a human on a real desktop
session before productization:

1. Type Chinese with a real OS IME (macOS Pinyin/Japanese, Windows Microsoft Pinyin):
   verify inline preedit, candidate selection, commit, newline, undo/redo, and focus
   ring behavior.
2. Use the real system clipboard with `Cmd/Ctrl+C`, `X`, `V`, `A`, `Shift+Insert` and
   the explicit copy/paste buttons, including rich/plain clipboard owners and images.
3. Drag-select text, use context menus, resize the window, minimize/restore and check
   accessibility/VoiceOver the actual controls.
4. Confirm Developer ID signing, notarization, and Gatekeeper behavior for a distributed
   `.app`; ad-hoc signing is not distribution signing.

The scripted real-window run uses Rune's scripted character key events, not the OS IME;
the headless IME test exercises Rune's `Ime::Preedit`/`Ime::Commit` runtime API, not a
live input method. Do not read either as real-IME acceptance.

### Headless commands and gate

```bash
BIN=/tmp/rune-spike-target/debug/proxybot-desktop-spike

# Light snapshot + tree
"$BIN" --snap desktop/artifacts/headless-light-gpu.png \
  --tree desktop/artifacts/headless-light-tree.json \
  --size 920x720 --scale 1 --theme light --at 0.6

# Scripted interaction: Chinese typing, theme toggle, wheel scroll, copy click
"$BIN" --script desktop/scripts/headless-script.json \
  --snap desktop/artifacts/headless-script-dark.png \
  --tree desktop/artifacts/headless-script-dark-tree.json \
  --size 920x720 --scale 1 --theme light --at 1.6 --settle

# CPU boot comparison against the GPU snapshot
"$BIN" --snap desktop/artifacts/headless-light-gpu.png \
  --cpu-boot desktop/artifacts/cpu-boot \
  --tree desktop/artifacts/headless-light-tree.json \
  --size 920x720 --scale 1 --theme light --at 0.6

# Automated semantic headless gate (light + scripted dark + tree assertions)
desktop/scripts/headless-gate.sh "$BIN" /tmp/pb2-headless-gate-out
```

### Bundle dry-run

```bash
desktop/scripts/bundle-dry-run.sh \
  /tmp/rune-spike-target/debug/proxybot-desktop-spike \
  desktop/artifacts/bundle-dry-run
```

The script builds a throwaway `ProxyBot Rune Spike.app` under `$TMPDIR`, ad-hoc signs it
with `codesign --force --sign -`, verifies it, checks `spctl --assess`, launches the
bundled executable with auto-exit, and writes signing/inventory/status logs. It never
writes `~/Applications` or keychains. Rune's `scripts/mac-app` installer reference was
inspected from the pinned commit, but not run: it installs into `~/Applications` with
atomic replacement, `flock`, LaunchServices registration and rollback, and depends on
`mac_app_bundle.py`, which is not in this sparse checkout. A full `rune bundle`/`rune-mac`
flow is therefore not validated.

## Measured evidence (debug build only)

All numbers below are from the **debug** binary on **macOS arm64** (Apple M4, 16 GB,
macOS 27.3.1, local Homebrew rustc 1.100.1). A release build was started but interrupted
by the session operator before completion; no release performance is claimed. Logs are
under `desktop/artifacts/logs/`.

| Area | Result | Evidence |
| --- | --- | --- |
| Headless light snapshot | 37 frames; GPU init 7.2 ms; first frame 80.39 ms; frame CPU mean 0.172 ms, p50 0.027, p95 0.129; 0/36 over budget after first; 64 layout nodes, 672 glyphs; no tree warnings | `headless-light-gpu.png`, `headless-light-tree.json`, `logs/headless-light.log` |
| Headless determinism | Same PNG and tree SHA-256 across two identical runs (`772a8574…`, `c02c8752…`) | `logs/headless-determinism.log` |
| Headless scripted interaction | 97 frames; GPU init 6.4 ms; first frame 80.70 ms; CPU mean 2.086 ms, p50 0.794, p95 9.906; 1/96 over budget; 27 animating/69 rest; Chinese script text present; 10,000-row list scrolled to rows 40–51 | `headless-script-dark.png`, `headless-script-dark-tree.json`, `logs/headless-script.log` |
| Large-list scroll bench (80 wheel events) | 88 frames; GPU init 6.6 ms; first frame 81.22 ms; CPU mean 9.155 ms, p50 9.561, p95 15.918; 1/87 over budget; 77 animating frames; mounted rows about 790–822 of 10,000 | `scroll-bench.png`, `scroll-bench-tree.json`, `logs/scroll-bench.log` |
| CPU vs GPU snapshot | Same-frame CPU painter snapshot vs GPU frame: 64 of 662,400 pixels differ, none by more than 2 (max 1); 679 instances (`--cpu-boot` log) | `cpu-boot/cpu.png`, `cpu-boot/gpu.png`, `cpu-boot/frames.jsonl`, `logs/cpu-boot.log` |
| Real window, default | Window found on screen (`ProxyBot Rune Spike`, 920×720); exit 0; setup 58 ms / first poll 103 ms; 13 produced, 14 received, bridge stopped; 48-byte draft | `real-window/window-default.png`, `real-window/status-default.json` |
| Real window, scripted | `--window-script` ran 1.23 s; dark=true, draft 75 bytes; Chinese text, theme toggle and row 40–51 visible; exit 0; bridge stopped | `real-window/window-script-dark.png`, `real-window/status-window-script.json`, `logs/real-window-script.log` |
| Real window, CPU-first only | `RUNE_CPU_FIRST=only`; window captured; exit 0; setup 58 ms / first poll 113 ms; bridge stopped | `real-window/window-cpu-first-only.png`, `real-window/status-cpu-first-only.json` |
| Debug idle-ish run (6.5 s auto-exit; 250 ms bridge tick) | Wall 6.60 s; max RSS 206,471,168 B (~197 MiB); user 1.09 s + sys 0.09 s; `ps` sampled 9.2% CPU/199.7 MB RSS at ~2.5 s and 27.7%/201.1 MB at ~4.3 s (lifetime %CPU); heartbeat updates redraw at 4 Hz | `real-window/idle-metrics.log`, `real-window/status-idle-metrics.json` |
| Real-window first-frame warning (earlier debug launch) | Rune warned first frame took 460 ms (setup 57, init 3, first view 71, window+GPU 328 ms) | `logs/real-window-first-frame-debug.log` |
| Bundle dry-run (debug binary) | Ad-hoc signed, `codesign --verify --deep --strict` rc 0, designated requirement satisfied, `TeamIdentifier=not set`, `spctl --assess` rejected rc 3; bundled executable launch rc 0; setup 152 ms / first poll 250 ms; sandbox extension warning in launch log | `bundle-dry-run/signing.txt`, `bundle-dry-run/inventory.txt`, `bundle-dry-run/launch.log`, `bundle-dry-run/status.json` |
| Windows x64 | **BLOCKED**: no rustup and no `x86_64-pc-windows-msvc` std/core (`E0463`); Cargo check rc 101; Windows-only Rune sources also not in the macOS sparse closure | `platform/windows-x64-check.log` |
| Pin check | 39 active crates, 101 key file hashes match pinned git blobs, `Cargo.git.toml` exact rev/features, `minimal/` clean | `logs/pin-check.log` |
| Headless regression gate | Passed semantic assertions on light and scripted-dark trees | `logs/headless-gate.log` |

Notes on these measurements:

- Debug idle CPU is **not** a production number: Rune's debug build is heavier, the
  automation status file forces main-thread file I/O (Rune warned `poll` blocked 26 ms in
  one CPU-first run), and the 250 ms bridge heartbeat intentionally redraws at 4 Hz.
  Release-build cold start, idle CPU/RSS and scroll budget remain mandatory gates.
- The CPU-first real-window run proves the software path opens and paints the same app;
  the log's default/GPU entries record only configured environment hints, not adapter
  introspection, so do not claim a specific GPU or software fallback beyond the observed
  screenshots/drift.
- The headless scroll benchmark is debug-only and exceeded the 16.67 ms budget on 1 of
  87 post-first frames (p95 15.9 ms); treat it as a warning sign requiring release
  measurement, not as a pass.

## Headless regression gate assessment

**Usable as a future UI regression gate, with caveats.** The same environment produced
byte-identical PNG and tree JSON on repeated headless runs, and the element tree exposed
keyed elements, text content, roles, labels, virtual-row keys and scripted state changes
without a display server. A good gate is therefore:

1. Rust runtime tests for interaction semantics (IME preedit/commit, copy/paste request
   plumbing, theme, virtual-row windowing, Tokio bounded queue/cancel/clean stop);
2. `desktop/scripts/headless-gate.sh` (keyed JSON tree assertions + scripted typing/theme/
   wheel + PNG existence);
3. normalized/tolerant PNG comparison as a visual-review artifact, not a sole hard gate.

Limits: pixel output can vary across Rune versions, OS/font fallback, scale, GPU/software
renderer and shader changes; it does not replace real-window IME, system clipboard,
accessibility, resize or signing checks. Pin the Rune rev and environment, assert
semantics from the tree, and keep PNG diffs tolerant/reviewable.

## Not claimed

- No production integration, no Lite release line change, no `minimal/` change.
- No Windows compile or run, no Linux/mobile validation.
- No real OS IME, real system clipboard, screen-reader, full `rune bundle`/`rune-mac`,
  Developer ID signing, notarization or Gatekeeper acceptance.
- No release-build performance measurement; no claim that debug timings generalize.
- No full network git-source build from `Cargo.git.toml` yet.
