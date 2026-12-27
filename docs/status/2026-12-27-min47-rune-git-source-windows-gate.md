# MIN-47 (PB2-D1-gate) — clean Rune git-source build + Windows x64 compile precheck

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-d1-rune-gate` at `.agents/worktrees/dsh-pb2-d1-rune-gate`
- **Base:** `main@eda54c5` (MIN-46 merged). No main/push/Linear/tag/Release changes.
- **Scope:** only `desktop/` manifest/lock/scripts/README, the Rune pin checker/record, the
  ADR gate status, and MIN-47 evidence/report. No `minimal/`, `crates/`, engine or Rune
  production changes other than the desktop spike manifest/pins.
- **Result:**
  - **D1 hard gate — clean git-source build: PASS**.
  - **Windows x64 compile precheck: PASS** (compile only; no Windows runtime/window
    evidence, so D3 still holds).
  - Evidence: `docs/status/evidence/min47/` (MANIFEST.sha256).

## 1. Clean git-source build (isolated CARGO_HOME + target)

Work dir: `/tmp/pb2-d1-rune-gate` (recreated for this gate; not referenced by the repo
manifest/lock/scripts as a dependency). Isolated `CARGO_HOME` had only the crates.io
registry cache seeded from `~/.cargo/registry`; **`~/.cargo/git` was not copied**, so
the Rune source was fetched fresh from the immutable URL+rev. Proxy:
`http://127.0.0.1:7897` (git `http.proxy`, `http.version=HTTP/1.1`,
`http.postBuffer=524288000`; Cargo `http.timeout=600`, `net.retry=3`,
`net.git-fetch-with-cli=true`). `RUNE_BUILD_REV` and `RUNE_DYLIB_ABI_FINGERPRINT` were
unset for every cargo command.

Commands (equivalent to `desktop/scripts/git-source-gate.sh /tmp/pb2-d1-rune-gate`):

```sh
cp desktop/Cargo.git.toml /tmp/pb2-d1-rune-gate/build/Cargo.toml
cp -a desktop/src /tmp/pb2-d1-rune-gate/build/src
env -u RUNE_BUILD_REV -u RUNE_DYLIB_ABI_FINGERPRINT \
  CARGO_HOME=/tmp/pb2-d1-rune-gate/cargo-home \
  CARGO_TARGET_DIR=/tmp/pb2-d1-rune-gate/target \
  GIT_CONFIG_GLOBAL=/tmp/pb2-d1-rune-gate/gitconfig \
  CARGO_NET_GIT_FETCH_WITH_CLI=true CARGO_HTTP_TIMEOUT=600 CARGO_NET_RETRY=3 \
  HTTPS_PROXY=http://127.0.0.1:7897 HTTP_PROXY=http://127.0.0.1:7897 \
  cargo generate-lockfile -vv
# then: cargo check --locked ; cargo test --locked
```

### Result (full logs in evidence)

- `cargo generate-lockfile -vv`: **exit 0, 37.94 s real** (13.25 s user, 3.27 s sys,
  max RSS 299,581,440 B). Cargo ran the git CLI fetch of
  `https://github.com/anomalyco/rune` `+fe9b5cfd…:refs/commit/fe9b5cfd…`; the fetch
  completed successfully, then `Updating crates.io index` and
  `Locking 73 packages to highest Rust 1.100.1 compatible versions`.
- `desktop/Cargo.lock` is the generated **git+https** lock: **74 packages total**,
  **50 Rune git packages** (49 `rune*` + `procwatch`), 23 registry packages with
  checksums, and the root `proxybot-desktop-spike`. Every git package source is exactly
  `git+https://github.com/anomalyco/rune?rev=fe9b5cfd5409a32d66958d3ecad4645197ae2c75#fe9b5cfd5409a32d66958d3ecad4645197ae2c75`;
  one `rune` package; no `/tmp` path, no `path` dependency for Rune, no psychoscript.
- `cargo check --locked`: **exit 0, 30.09 s build** (30.12 s real, 55.31 s user,
  3.96 s sys, max RSS 1,697,693,696 B); checked 37 `rune*` crates plus the desktop
  crate from the git checkout. `cargo test --locked`: **7 passed, 0 failed** (40.20 s
  build). Build/test logs: `git-source-check.*`, `git-source-desktop-test.log`.
- **Real `rune-preview/build.rs` participated.** The cargo build-script run output
  (`target/debug/build/rune-preview/*/run/stdout`, copied as
  `rune-preview-build-script-stdout.txt`) contains:

  ```text
  cargo::rustc-env=RUNE_BUILD_REV=fe9b5cfd5409a32d66958d3ecad4645197ae2c75
  cargo::rustc-env=RUNE_DYLIB_ABI_FINGERPRINT=hot-disabled
  ```

  No `local-spike-fixture`, no env override; the build script is the real file from
  the pinned commit.
- The cargo git checkout is `.../cargo-home/git/checkouts/rune-c9b805e9ed8a3730/fe9b5cf`;
  `git rev-parse HEAD` = `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`; tracked working
  tree is clean (`git status --porcelain --untracked-files=no` empty; only cargo's
  `.cargo-ok` untracked marker). The checkout is the full repository (16,131 tracked
  files), not the D0 sparse checkout with empty placeholders. No undeclared source
  changes.

### Committed state after the gate

- `desktop/Cargo.toml` **switched from the `/tmp/rune-research` path link to the fixed
  git URL + rev**; `desktop/Cargo.git.toml` retains the same dependency table for
  clean-copy workflows. `desktop/Cargo.lock` is the generated git+https lock above
  (also copied to `docs/status/evidence/min47/git-source-Cargo.lock`).
- `desktop/scripts/check_rune_pin.py` now expects both manifests to pin the git source,
  checks a git-source lock (50 git packages at the same rev, no path Rune, registry
  checksums), auto-discovers the cargo git checkout from `$CARGO_HOME`, and accepts
  `--rune-src`. `desktop/rune-pin.json` was refreshed: lock SHA-256
  `65344b6c2c4d982830571088303ea8c02197fcf5529db9fcaba45911fc7b4466`, still 7,594
  blob-verified macOS closure blobs, 39 active crates, 6 license copies; the
  verification note now records the git checkout/git-source lock.
- `desktop/scripts/git-source-gate.sh` reproduces the whole clean sequence in a work
  dir (never reuses the committed lock; seeds only the registry cache; cargo git cache
  lives under the isolated `CARGO_HOME` and is reusable across reruns). It verifies the
  lock shape, checkout HEAD/cleanliness, and the build-script env output before
  printing `GIT-SOURCE GATE PASS`.
- Post-switch checks: `cargo fmt --check` exit 0; `cargo clippy --all-targets --no-deps
  -- -D warnings` exit 0; `cargo build --locked` exit 0; headless gate exit 0; pin
  check exit 0 (explicit `--rune-src` and auto-discovery); a re-run of
  `git-source-gate.sh` reproduced an identical lock (`lock_identical_after_script_rerun=yes`).
- `desktop/README.md` gate/evidence sections and `docs/adr/0019-rune-native-ui-feasibility.md`
  were updated: D1 clean git-source gate is PASS; Windows compile is PASS; D3 still
  holds (release performance, Windows real-window smoke, real IME/clipboard/a11y,
  signing/notarization, pinned-toolchain 1.99.1 validation etc.).

## 2. Windows x64 compile precheck (isolated rustup)

Installed an **isolated** rustup under `/tmp/pb2-d1-rune-gate/rustup-home` (no system
change; `--no-modify-path`), with profile `minimal`, toolchain `1.100.1` host
`aarch64-apple-darwin` and target `x86_64-pc-windows-msvc`. `rustup-init` was downloaded
with a resumable curl loop via the proxy (11,461,264 bytes, attempt 1 rc=0); rustup
downloaded the 4 components successfully; log `rustup-install.log`, exit marker
`rustup-install.exit` (exit 0). `rustup target list --installed` shows both
`aarch64-apple-darwin` and `x86_64-pc-windows-msvc`; `rustc --print target-libdir
--target x86_64-pc-windows-msvc` resolves inside the isolated toolchain (evidence
`windows-rustup-*`, `windows-target-libdir.txt`).

Using the Windows-target rustup cargo, **the clean git-source desktop build**:

- `cargo check --locked --target x86_64-pc-windows-msvc` (in the isolated build dir with
  the generated git-source lock): **exit 0, 25.00 s**. It checked 39 `rune*`
  compilation units including **`rune-win32`, `rune-win-com`, `rune-window`** and the
  desktop crate. Windows-only Rune sources were present in the full git checkout at the
  pinned rev (no missing source errors; `rune-win32` 75 files, `rune-win-com` 20 files,
  `rune-window` 166 files recorded in `windows-only-rune-sources.txt`; tree in
  `windows-tree-desktop.txt`, 246 lines).
- `crates/proxybot-core` `cargo check --locked --target x86_64-pc-windows-msvc`:
  **exit 0, 3.86 s** (tree `windows-tree-core.txt`).
- `desktop/scripts/windows-target-gate.sh` reproduces the toolchain/target setup and both
  checks; rerun passed (`windows-script-rerun.log`).

This is **compile-only**: no Windows runtime, real window, installer, packaging or
signing claim. The D0 `E0463`/missing-std log remains in
`desktop/artifacts/platform/windows-x64-check.log` as historical evidence of the
previous block; it is superseded for compile by this isolated-target run.

## 3. Evidence index (all under `docs/status/evidence/min47/`)

| Evidence | What |
| --- | --- |
| `git-source-generate.log`, `git-source-generate.exit` | full `cargo generate-lockfile -vv` output + `/usr/bin/time -l` (37.94 s), exit 0 |
| `git-source-check.log`, `git-source-check.exit`, `git-source-desktop-test.log` | locked clean check (30.09 s) and 7/7 tests from git source |
| `rune-preview-build-script-stdout.txt` | real build-script output: `RUNE_BUILD_REV=fe9b5cfd…`, `RUNE_DYLIB_ABI_FINGERPRINT=hot-disabled` |
| `gate-environment.txt` | cargo/rustc versions, proxy, checkout path/HEAD/cleanliness, RUNE_* env unset |
| `git-source-Cargo.lock`, `git-source-tree-desktop.txt`, `lock-reproducibility.txt` | generated lock, host tree, script rerun lock identical |
| `rustup-init-download.log`, `rustup-install.log`, `rustup-install.exit` | isolated rustup install (resumable download + 1.100.1 + Windows target) |
| `windows-rustup-toolchains.txt`, `windows-rustup-targets-installed.txt`, `windows-target-libdir.txt` | installed toolchain/target proof |
| `windows-check-desktop.log`, `windows-check-desktop.exit`, `windows-tree-desktop.txt`, `windows-only-rune-sources.txt` | Windows target desktop check 25.00 s, exit 0; Rune Windows crate sources present |
| `windows-check-core.log`, `windows-check-core.exit`, `windows-tree-core.txt` | Windows target core check 3.86 s, exit 0 |
| `git-source-script-rerun.log`, `windows-script-rerun.log` | validated gate script reruns (cached; exit 0) |
| `desktop-fmt.txt`, `desktop-clippy.txt`, `git-source-desktop-build.log`, `headless-gate-after-git-switch.log` | post-switch desktop gates: fmt/clippy/build exit 0; headless gate exit 0 |
| `pin-check.log`, `pin-check-autodiscovery.log` | adapted pin checker against the cargo git checkout: 7,594 blobs, 39 crates, 6 licenses, git-source lock shape; both explicit and auto-discovered |
| `gates.txt`, `MANIFEST.sha256` | consolidated exit summary and SHA-256 of all evidence files |

Reproduce the two experiments:

```sh
desktop/scripts/git-source-gate.sh /tmp/pb2-d1-rune-gate
desktop/scripts/windows-target-gate.sh /tmp/pb2-d1-rune-gate
# optional pin verification (auto-discovers the gateway cargo home checkout):
CARGO_HOME=/tmp/pb2-d1-rune-gate/cargo-home \
  python3 -I desktop/scripts/check_rune_pin.py
```

**Resumable/failure strategy:** `git-source-gate.sh` retries
`cargo generate-lockfile` up to 5 times while keeping the isolated cargo git DB and
registry cache, sets `CARGO_HTTP_TIMEOUT=600` / `CARGO_NET_RETRY=3`, and uses
`rune-preview/build.rs` output as proof before printing PASS. `windows-target-gate.sh`
uses `curl -C -` + retry for `rustup-init` and reuses the isolated rustup home/toolchain
on reruns; if download/install fails it exits non-zero and the gate stays open. On this
run both gates genuinely completed; failure was not masked as PASS.

## 4. What remains (D3 / not claimed)

- **D1 hard gate is now satisfied** by the clean git-source lock/build/test evidence above;
  supervisor should confirm closure.
- **D3 still held**: release-profile cold-start/idle/RSS/scroll/packaging measurements;
  **Windows real-window/scripted runtime smoke** (this run is compile only); real OS
  IME candidate/preedit, physical clipboard/selection, accessibility/VoiceOver,
  resize/minimize/multi-monitor; `rune bundle`/`rune-mac`/live installer; Developer ID
  signing/notarization; pinned toolchain 1.99.1 validation (this run used rustc/cargo
  1.100.1 in both Homebrew and the isolated rustup); full transitive
  dependency/license/supply-chain gate; long-lived soak/memory.
- The pin blob set in `rune-pin.json` remains the 39-crate macOS closure (7,594 blobs);
  the additional 11 target-only Rune packages are pinned by the same git-source lock
  and git checkout HEAD, and `rune-win32`/`rune-win-com` were compiled on the Windows
  target, but they are not individually blob-hashed by the existing checker.
- The gate was exercised on this macOS host with the local proxy; a clean CI runner
  will need network access to GitHub/crates.io and its own rustup/target install.
- No engine (MIN-45), `minimal/`, `crates/proxybot-core`, Rune production code, main,
  Linear, tag or Release was changed by this worktree.
