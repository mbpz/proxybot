# MIN-37 (PB2-D4) — Rune Traffic UI, typed query/detail/export and 100k benchmark

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d4-traffic` at
  `.agents/worktrees/claude-pb2-d4-traffic`; accepted by the supervisor and
  fast-forward merged into `main` at `528afb3`.
- **Base:** `main@c6b9b2f`; latest `main@aa7a468` (D5-A/B/C foundation) merged
  before final validation (`e170e49`); D5 files/core/engine were not edited.
- **Commits:** `1570908` typed traffic bridge/virtual shell; `9111ff4`
  detail/export/filter safety + D4 tests; `e170e49` merge `main`; `528afb3`
  D4 gates, 100k benchmark, docs and evidence.
- **Status:** D4-A/B/C/D/E implemented, independently verified and merged into
  `main`; **MIN-37 is Done**. Inherited platform/package limits remain as listed.
- **Contract / limits:** [`docs/desktop-traffic-contract.md`](../desktop-traffic-contract.md).

## 0. What was delivered

### D4-A — typed traffic bridge through D3 backend worker

- New typed commands/events over the existing D3 Tokio bridge and dedicated
  `pb2-engine-backend` worker: `TrafficQuery` (`ListRequests` / `ListFilter` /
  `PageCursor`), `TrafficDetail` (`RequestDetail` + `TlsHosts` + `WsHosts` +
  `WsFrames`), `TrafficExport` (real Engine/Lite `write_har` bounded writer),
  and coalescible `TrafficLive` batches from real engine `subscribe()` events.
- Bounded command queue (16, non-blocking typed rejection), bounded event queue
  (8, drain 4/frame), coalescible `TrafficLive` batches with row cap 256 and
  overflow counter, existing backpressure counters, explicit shutdown/join and
  D2 profile-lease guard ordering preserved. UI thread never queries SQLite/TLS/
  sockets/large files; no second DB/JS/store.
- Request-id/generation correlation ignores stale responses; page cursor comes
  from the last kept row when the path post-filter stops mid-page, avoiding
  omissions/duplicates.

### D4-B — Traffic virtual rows, filters, live/pause/refresh/clear/narrow

- Virtual rows render method/status/host/path/source/protocol/time/duration/
  app/error with redacted summary display; filters `q` (host/path/app),
  `host` exact, `path` narrowing extension, `app`, `method`, `status` class,
  `source` (`source_type`) use shared Engine/Lite semantics and AND combination.
- Real live events arrive via `TrafficLive` without manual refresh; filtered
  events are counted, duplicates deduped; live/overflow/gap counters surfaced.
- Manual refresh (`traffic-refresh-button` and toolbar snapshot refresh),
  pause/resume labelled **“暂停 UI 更新（冻结视图）” / “恢复 UI 更新”** with
  explicit “捕获仍在继续” wording (no engine pause API claimed), typed
  `ClearCaptures` resetting rows/selection/cache/export, loading/empty/error/
  ready states, and narrow layout at `640x520` (sidebar 130pt, compact keyed
  filter rows, action buttons visible, no tree layout warnings).
- Real engine fixture parity test compares UI pagination/filter results against
  `proxybot_core::ListFilter::matches` over the same fixture, including q/host/
  path/app/method/status/source and combined filters, with no duplicates or
  omissions.

### D4-C — on-demand detail, bounded cache, truncation, sensitive cleanup

- Row click issues `TrafficDetail` on demand; detail shows summary/duration/
  raw error/SNI/TLS attempts/WS host+frames/request+response headers/bodies and
  explicit cURL.
- Bounded cache: 4 entries / 512 KiB; body preview 16 KiB UTF-8-safe truncation
  with explicit `ui_truncated`; headers 128 entries / 4 KiB value; WS 100
  frames / 8 KiB payload; detail/export/cache cleared on selection switch,
  close, filter apply/reset, leaving Traffic, disconnect/closing/closed,
  quit/force cleanup, `AppState::Drop`, and bridge shutdown.
- Sensitive headers/body/raw error/path never enter ordinary logs/diagnostics/
  toasts/status; status carries counters only and test asserts no `D4-*`
  secrets in status/diagnostics/ordinary tree after detail close/exit.

### D4-D — explicit export boundaries

- HAR export requires explicit button click, reuses real Engine/Lite
  `write_har` + `HarMetadata` with a 2 MiB fail-closed bounded writer; content
  appears only in explicit `traffic-export-panel` (512-byte preview) and copy
  requires explicit `traffic-copy-har-button`; never in status/logs; cleared on
  filter/selection/exit. Path post-filter export returns typed gap rejection.
- cURL copy requires explicit detail button and ports Lite `curl.js` safety
  rules to Rust: POSIX single-quote escaping, sh/zsh only, Host authority
  ambiguity rejection, `--globoff`, content-length skip, decoded-from/`@`
  header refusal, complete/none body state only, truncated/unknown body
  fail-closed, NUL refusal; no status/log output.
- Pause control is explicitly UI freeze only; no claim of stopping capture.

### D4-E — fixtures, parity, benchmark, regression evidence

- 5 new real-engine D4 tests added to 26 existing D3 tests (31 shell unit tests
  total) + 4 D5 model harness tests from merged main (`desktop-test.txt`):
  - filter/pagination parity vs core fixture, empty reset/narrow window;
  - on-demand detail/WS/TLS/error/truncation/cURL/HAR/secret cleanup;
  - live filter, pause/resume backfill, gap marker/refresh, concurrent
    pagination + live event ordering/dedupe;
  - state rules (stale generation, dedupe, row cap, live batch merge, cache
    bounds);
  - 100k history + continuous real proxy events benchmark.
- `d4-traffic-gate.sh`: real temp profile + seeded 40-row fixture; headless
  scripted regular and narrow (`640x520`) runs covering typing filter/apply,
  row detail open/close, pause/resume, Load older, explicit HAR export; asserts
  keys/tree/no warnings/filtered rows/export panel/status cleanup/no secrets.
- `traffic-bench.py`: 100k SQLite history fixture headless filter/pagination/
  detail/pause/scroll run plus real-window 100k profile with 40 continuous real
  proxy requests; records device, wall time, RSS, loaded/mounted rows, cache,
  live counters, port/profile-lock release.
- `release-perf-gate.py`: D4 adds one bounded initial `TrafficQuery` event, so
  idle expected `produced <= 3` / `event_count <= 2` (snapshot + connection +
  initial traffic query; no periodic events). All 27 checks pass.

## 1. Verification results

- **desktop tests:** 31 passed + 4 D5 model harness tests passed
  (`desktop-test.txt`); includes all 5 new D4 tests.
- **clippy `-D warnings` / fmt:** pass (`desktop-clippy.txt`,
  `desktop-fmt.txt`).
- **crates regression after merge:** all workspace tests pass
  (`crates-tests.txt`; core/engine including D5 tests).
- **minimal regression:** 43 unit + 8 profile integration passed
  (`minimal-tests.txt`).
- **pin check:** pass (`pin-check.txt`; fixed Rune rev, 7594 blobs, 39 crates,
  6 licenses, 307 lock packages, allowed proxybot path deps; no lock/manifest
  changes in D4).
- **D4 functional headless gate:** pass (`d4-traffic-gate.log`, regular and
  narrow PNG/tree/status) — filter/apply, detail/close, pause/resume, Load
  older, HAR export panel, status counters/cleanup/no secret.
- **D3 functional headless regression:** pass
  (`d3-regression/headless-gate.log`).
- **Release perf gate regression:** 27/27 PASS
  (`d3-regression/release-perf-gate.txt`, `perf-summary.json`):
  - release binary 57,649,200 B (54.98 MiB), SHA-256
    `ef65ed93…71d175a`
  - cold setup max 110 ms, first poll max 162 ms
  - idle 16 s CPU 0.24 s (marginal −0.02 s), RSS 182.95 MiB (growth +160 KiB),
    idle `produced=3`/`event_count=2` (bounded initial traffic query, no
    periodic events)
  - input→encoded p95 8.37 ms / max 14.06 ms
  - scripted p95 1.41 ms, 0/181 over-budget, RSS 134.7 MiB
  - scroll p95 2.07 ms, 0/96 over-budget, mounted rows 20, RSS 130.8 MiB
  - headless light first frame 41.32 ms; backend marker, listener cleanup,
    window cleanup, ports freed all PASS
- **100k traffic benchmark** (`bench/traffic-bench.json`,
  `bench/traffic-bench.txt`):
  - device: `macOS-27.3.1-arm64-arm-64bit` arm64
  - seeded 100,000 requests; headless scripted run: wall 4.26 s, RSS 144.3 MB,
    method=POST filter total 33,333 matching / 400 loaded rows, 10 mounted
    virtual rows, cache 0 after detail close, no tree warnings; bounds
    loaded ≤1,000, mounted ≤64, cache ≤4/512 KiB, RSS ≤512 MiB all pass.
  - continuous real-window events on the 100k profile: 40/40 real proxy
    requests, wall 6.1 s, RSS 201.2 MB, live_received 40, live_inserted 37,
    live_duplicates 3 (overlap with initial page/dedupe), filtered 0,
    overflow 0, loaded rows 236 ≤1,000, cache 0, proxy/transparent ports freed,
    profile lock released.

## 2. Gaps / limits (recorded for coordination; crates not edited)

- **Core/Engine gaps:** `ListFilter` has no path-only field (D4 bounded
  post-filter extension; HAR path filter rejected typed); `RequestSummary` has
  no error field (list error column uses redacted detail-cache error only);
  engine has no capture-pause API (UI freeze labelled accurately). These are
  recorded in `docs/desktop-traffic-contract.md` §7 for core/engine
  coordination and were not patched in `crates/` or `minimal/` per ownership.
- **D2 discovery:** desktop still does not publish `profile.json` (no HTTP UI
  listener); OS profile lease, cleanup ordering and Busy/schema behavior remain
  as D3.
- **D5 ownership:** D5 files (`desktop/src/d5_*.rs`, `desktop/tests/
  d5_model_harness.rs`, crates/core/engine D5 additions) were merged from
  `main@aa7a468` unchanged and not edited by D4. D4 adds only owned desktop
  files/new `traffic.rs`, scripts, docs/evidence.
- **Blocked inherited:** Windows x64 real-window, physical OS IME/Cmd/
  VoiceOver/accessibility, signing/notarization, full bundle validation and
  long soak remain blocked/unverified (see `blocked-environment.txt`).
- Full network-isolated `git-source-gate.sh` was not rerun; `check_rune_pin.py`
  passes against the pinned checkout/lock and no dependency/lock files changed.
- HEADLESS D4 gate status at exit shows export cleared (`traffic_export_active
  false`, bytes 0) because process exit runs sensitive cleanup; the explicit
  export panel is asserted in the captured tree before exit, and detail cache 0
  confirms cleanup.

## 3. Evidence index (`docs/status/evidence/min37/`)

`desktop-test.txt`, `desktop-clippy.txt`, `desktop-fmt.txt`, `crates-tests.txt`,
`minimal-tests.txt`, `pin-check.txt`, `release-binary.json`,
`d4-traffic-gate.log`, `d4-traffic-gate/{regular,narrow}.{png,-tree.json}` +
`regular-status.json`/`narrow-status.json`, `bench/traffic-bench.{json,txt}` +
`bench/*`, `d3-regression/headless-gate.log`, `d3-regression/headless/*`,
`d3-regression/release-perf-gate.txt`,
`d3-regression/release-perf/perf-summary.json` + logs/statuses,
`blocked-environment.txt`, `scope-boundary.txt`, `MANIFEST.sha256`.

## 4. Files changed vs `main@aa7a468`

- Modified owned desktop files: `desktop/src/{main,app,bridge,components,
  diagnostics,engine_backend,tests}.rs` (existing owned set; note `navigation`,
  `rune_ui.rs`/`lifecycle.rs`/`theme.rs`/`dialogs.rs`/`redaction.rs` not
  modified); new `desktop/src/traffic.rs`.
- Scripts: `desktop/scripts/{d4-traffic-gate.sh,d4-traffic-script.json,
  d4-bench-script.json,traffic-bench.py}`; updated
  `desktop/scripts/release-perf-gate.py` idle allowance for bounded initial D4
  traffic query.
- Docs/evidence: `docs/desktop-traffic-contract.md`,
  `docs/status/2026-12-27-min37-pb2-d4-traffic.md`,
  `docs/status/evidence/min37/*`, small `desktop/README.md`, root `README.md` /
  `README.zh-CN.md` pointers.
- Unchanged vs `aa7a468`: `crates/`, `minimal/`, `.github/`, D5 desktop files,
  `desktop/Cargo.toml`/`Cargo.lock`/`rune-pin.json`/licenses, other worktrees;
  no main/push/Linear/tag/Release changes.
