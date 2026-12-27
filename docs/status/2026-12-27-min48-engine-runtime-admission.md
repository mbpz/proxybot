# MIN-48 (PB2-D1b2) — engine CA/Hudsucker capture proxy, transparent adapter and bounded admission

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d1b2-runtime` at
  `.agents/worktrees/claude-pb2-d1b2-runtime`
- **Base:** `main@1a1ec8f` (MIN-45 `proxybot-engine` slice merged). No main push, Linear
  state change, tag, Release, desktop/Rune change, or Gateway/WireGuard runtime change.
- **Status:** assigned engine-runtime slice implemented and locally verified, plus
  supervisor-review follow-up fixes; **MIN-48 remains In Progress pending supervisor
  re-review/merge** (Linear is not marked Done).
- **Delivery commits:** initial MIN-48 delivery `101eb1e` (this status file was added
  there); first supervisor-review follow-up `58f2cdc` (F2–F5 + off-worker status); residual
  F1 follow-up is the commit that updates this file (SHA reported to the supervisor). No
  main/push/Linear/tag/Release changes.

## 0. Result

`proxybot-engine` now owns the CA lifecycle, Hudsucker capture proxy composition,
`CaptureHandler` HTTP/WS/TLS body capture, transparent adapter listener, bounded request
admission, and the capture runtime start/stop/shutdown/join/port-cleanup lifecycle.
`minimal/` is a thin adapter that injects CLI/Web/platform configuration, serves the
embedded static Web UI through axum, implements the authenticated gateway handoff
provider, and keeps Gateway/WireGuard runtime (MIN-49) and maintenance/platform commands
untouched.

Highlights:

- **HIGH bounded admission fixed in `Engine`:** the unbounded worker `mpsc::channel` and
  unbounded reply channel were replaced with bounded `sync_channel(request_capacity)` and
  `sync_channel(1)` replies. Admission uses non-blocking `try_send` and a documented
  **reject, never block** policy: queue full returns typed
  `CoreError::Busy { capacity }` (`CoreErrorKind::Unavailable`, HTTP 503 through the existing
  Web mapping). `EngineConfig::request_capacity` defaults to 1024 (minimum 1).
  `Engine::metrics()` exposes capacity, queued, in-flight, peak queued, accepted, completed,
  aborted, busy-rejected and unavailable-rejected counters.
- Cancel/close state is atomic and checked before and after admission; control wake-ups use
  non-blocking `try_send`, so a full queue cannot delay cancellation. On cancel/close the
  worker drains queued requests and explicitly rejects them with `Cancelled`/`Closed`, and
  cannot block while holding the sender lock. The response-body tee's completion channel is
  also bounded (capacity 1), leaving no unbounded `mpsc` channel in `proxybot-engine`.
- **CA + capture proxy + transparent adapter moved into the engine runtime:**
  `crates/proxybot-engine/src/runtime/{ca,handoff,capture,transparent,server,mod}.rs`.
  `minimal/src/{ca,capture,transparent}.rs` are thin adapters; `minimal/src/main.rs` starts
  and stops `proxybot_engine::CaptureRuntime` instead of composing Hudsucker/transparent
  tasks itself.
- **Lite compatibility preserved:** CLI arguments, default ports, Web/SSE/routes, embedded
  Web assets, CA files (`ca.pem`/`ca.key`) and `/ca.crt`, SQLite schema/DB, device identity
  semantics, authenticated handoff verification, log/redaction behavior, stop/port release,
  and package/install/release files are unchanged. No Gateway/WireGuard runtime file,
  desktop/Rune file, `.github/` workflow, `minimal/web/*`, or package/install/uninstall
  script was modified.
- **Supervisor-review follow-up (MIN-50 F1–F4 + cleanup):** moved `GatewayStatus` probing
  off the store worker onto a dedicated single-flight cancel-aware status boundary; added
  worker panic supervision with a terminal failed state and consistent rejection across
  typed/HAR/lifecycle-gated registry paths; made concurrent `join()` wait on a shared
  completion signal; lifecycle-gated the public registry handle; and removed MIN-48's
  dead-code module allows/duplicate test helper where safe. See §3.1. A residual F1
  follow-up then moved the synchronous status wait off Tokio runtime workers via
  `spawn_blocking`, bounded pending Web status requests and engine status waiters, and
  added 2-worker Tokio runtime/cancel-close regressions; see §3.2.

## 1. Bounded admission design (HIGH priority)

Policy: **reject immediately when full; never grow an unbounded queue and never block a
capture task waiting for worker capacity.**

- `EngineConfig.request_capacity` (default `DEFAULT_REQUEST_CAPACITY = 1024`, clamped
  minimum 1) sizes `std::sync::mpsc::sync_channel::<WorkerRequest>`.
- `Engine::send_request` allocates a bounded one-slot reply channel, reserves a metric slot
  under the sender mutex, calls `try_send`, and releases the lock before waiting for the
  reply. `TrySendError::Full` returns `CoreError::Busy { capacity }` without sleeping;
  `Disconnected` maps to the current lifecycle error (`Cancelled`/`Closed`).
- `CoreError::Busy { capacity }` maps to `CoreErrorKind::Unavailable` and displays
  `engine busy: request queue full (capacity N)`. Lite Web maps `Unavailable` to HTTP 503
  with no route or contract change.
- `cancel()`/`shutdown()` set the atomic lifecycle state first; `send_control()` uses
  `try_send` and may safely be dropped when the queue is full because the worker checks the
  atomic state before receiving/after each operation and drains queued work with
  `Cancelled`/`Closed` on exit.
- Metrics (`EngineMetricsSnapshot`): `request_capacity`, `queued`, `in_flight`,
  `peak_queued`, `accepted_total`, `completed_total`, `aborted_total`,
  `rejected_busy_total`, `rejected_unavailable_total`.
- `TeeBody` response capture uses a bounded `tokio::sync::mpsc::channel(1)` with `try_send`
  for its single final `BodyCapture` message.

Deterministic tests in `crates/proxybot-engine/src/api.rs::admission_tests` use a test-only
blocking worker request to hold the worker in-flight and fill the queue exactly:

- `bounded_queue_rejects_with_busy_and_records_backpressure_metrics` — queue full returns
  `Busy` in <200 ms, metrics peak/queue/accepted/busy/completed match, then drains.
- `cancel_rejects_queued_work_without_waiting_for_a_full_queue` — cancel returns promptly
  with a full queue; queued caller receives `Cancelled`; abort metric increments; follow-up
  call is rejected as unavailable.
- `shutdown_and_join_reject_queued_work_with_closed_and_restart_cleanly` — `join()` stops a
  full active engine, queued caller receives `Closed`, aborted count increments, and a new
  engine opens the same SQLite path cleanly.
- `request_capacity_is_always_at_least_one` — zero capacity clamps to 1.

## 2. Engine-owned runtime assets (real code moved)

| Asset | Engine module | Notes |
| --- | --- | --- |
| CA generation/loading/validation/permissions | `runtime/ca.rs` | Moved from `minimal/src/ca.rs`; persists/validates `ca.pem`/`ca.key` with the same messages and Unix `0600`; tests cover create/reload and corrupt-key failure. |
| Authenticated handoff boundary | `runtime/handoff.rs` | New transport-neutral `HandoffProvider` trait + `NoHandoff` default. Lite implements it for `HandoffRuntime` in `minimal/src/capture.rs`; `VerifiedPeer`/`PeerObservation` mapping stays typed. |
| Hudsucker proxy composition + HTTP/WS/TLS capture handler | `runtime/capture.rs` | Moved HTTP request/response tee, body-state capture, gzip/deflate/br decoding, WebSocket frame capture, TLS SNI/passthrough/TLS-attempt recording, connection-scoped metadata and handoff identity resolution. Uses `CaptureSink` trait implemented by `Engine` and Lite `Store`. |
| Transparent adapter listener | `runtime/transparent.rs` | Moved first-byte/preamble/http-header/TLS-record/proxy-handshake timeouts, bounded connection limiter/stats, SNI parser, HTTP absolute-form rewrite/header stripping, WireGuard preamble verification. Added graceful listener shutdown via watch + JoinSet abort/drain; kept `serve`/`serve_with_tls_port`/`serve_on_listener` compatibility. |
| Capture runtime lifecycle | `runtime/server.rs` | `RuntimeConfig` (listeners, explicit proxy address, CA dir, capture sink, engine control, rules/passthrough, handoff provider, optional upstream TLS roots, join timeout) and `CaptureRuntime::{start,signal_shutdown,shutdown,stop,join}`. Pre-binds explicit + transparent listeners, loads CA, builds Hudsucker authority/proxy, starts tasks, stops accepting, joins with bounded timeout/abort fallback, closes/joins the engine worker and releases ports. `Drop` signals and aborts tasks. |
| Engine admission/metrics/error | `api.rs`, `proxybot-core/src/error.rs` | Bounded worker queue, reply channels, lifecycle drain, metrics snapshot, `CoreError::Busy`. |

Runtime dependencies added to the engine and pinned by the boundary allow-list:
`hudsucker 0.25`, `hyper-rustls 0.27` (HTTP/1 + TLS), `webpki-roots 0.26`,
`http-body-util`, `flate2`, `brotli`, plus Tokio `io-util/net/rt/time/macros` features.
No axum, Web UI types, embedded Lite frontend, Rune or desktop stack is in the engine.

Runtime upstream TLS note: when `RuntimeConfig.upstream_tls_roots` is empty (normal Lite
startup) the engine uses the same Hudsucker `with_rustls_connector(webpki roots)` path as
before. The optional extra-root path used by the hermetic local TLS integration test builds
a custom hyper-rustls HTTP/1 connector with webpki roots plus supplied DER roots; it does
not alter the default WebSocket TLS connector behavior.

## 3. Lite adapter changes / compatibility

| Lite file | Change |
| --- | --- |
| `minimal/src/ca.rs` | Thin re-export of engine `CaMaterial`/`load_or_create`/`issuer`. |
| `minimal/src/capture.rs` | Thin generic adapter: type aliases `CaptureState`/`CaptureHandler` specialized to Lite `HandoffRuntime`; implements `HandoffProvider` for `HandoffRuntime`; preserves all 8 capture metadata/handoff tests against real Lite signer/verifier types. |
| `minimal/src/transparent.rs` | Thin adapter re-exporting engine `serve`/`serve_with_tls_port`/`parse_sni`/`rewrite_http_head`/`TransparentConfig`/stats plus concrete `HandoffRuntime` wrappers; preserves all 8 timeout/preamble/TLS-tunnel integration tests. |
| `minimal/src/store.rs` | Implements engine `CaptureSink` and `EngineControl` for `Store`, delegating to its inner `Engine`. |
| `minimal/src/main.rs` | Removed direct CA/Hudsucker/transparent composition; builds `proxybot_engine::RuntimeConfig` with CLI/platform setup and handoff runtime, starts `CaptureRuntime`, serves Web/CA page from saved CA PEM, and calls `runtime.shutdown().await` on Ctrl+C. CLI args/defaults and startup output unchanged. |

Scope preserved:

- `desktop/` and Rune trees untouched.
- `.github/` workflows untouched (including release/workflow files).
- `minimal/web/*`, `minimal/install.sh`, `minimal/uninstall.sh`, `minimal/package.sh`,
  `minimal/package.ps1`, `minimal/THIRD_PARTY.md`, `minimal/Cargo.toml` untouched.
- Gateway/WireGuard runtime files (`gateway*.rs`, `launchd.rs`, `maintenance.rs`,
  `wireguard_*.rs`, `singbox_config.rs`, `sniff.rs`, `tun_probe.rs`) content untouched;
  existing WireGuard runtime tests (including real Hudsucker/transparent/registry tests and
  TLS MITM soak) still compile and pass through the adapters.
- CA paths/URL (`data_dir/ca.pem`, `ca.key`, `http://<lan>:<ca_port>/ca.crt`), DB path
  (`data_dir/history.sqlite`) and Web API shapes are unchanged.
- No log/redaction code was changed; handoff error strings continue to come from Lite's
  `gateway_handoff` types.

## 3.1 Supervisor-review follow-up (MIN-50 F1–F4 + cleanup)

Review baseline: supervisor independently reviewed MIN-48 at `101eb1e` and reported F1–F4
against `crates/proxybot-engine` (`docs` in the MIN-50 review branch). The characterization
PoCs were replaced by fixed regression gates in
`crates/proxybot-engine/tests/min50_review.rs` plus unit lifecycle tests in `api.rs`.

- **F1 — GatewayStatus provider moved off the worker:** `Engine::open_with_config` takes
  the provider out of the worker config and installs a `GatewayStatusRuntime` boundary.
  `Query::GatewayStatus` is intercepted in `Engine::query` and never enters the bounded
  worker queue. Each probe runs on a dedicated `proxybot-gateway-status` thread;
  concurrent queries share one in-flight `GatewayFlight` (single-flight), panics are
  caught per provider call and returned as typed `Internal` without killing the worker,
  and `cancel()`/`shutdown()`/failure wake status waiters via a condvar (plus a bounded
  50 ms recheck timeout). Slow/blocked `ps`/`ifconfig`/`route` probing therefore cannot
  starve capture (`record_request`), persistence or queries, and cancel returns promptly
  without waiting for the provider closure. The provider is invoked only after the
  lifecycle is active; no-provider behavior remains `Unsupported` (and `Closed`/`Cancelled`
  after lifecycle transition).
- **F2 — worker panic supervision + terminal failed state:** the worker loop wraps request
  dispatch in `catch_unwind` (borrow-based dispatch keeps the current reply sender alive
  until failure handling), catches any outer loop panic as well, transitions lifecycle to
  `FAILED` with the retained panic message, rejects the current and queued requests with
  typed `CoreError::Internal { message: "engine worker failed: …" }`, and wakes status
  waiters. `send_request` failure fallback is `Internal` (`"engine worker stopped
  unexpectedly"`) instead of `Closed`; `write_har`/`har_summary` and the
  `DeviceRegistry` handle check the same lifecycle and reject `Internal` after failure;
  `join()` surfaces the failed state instead of `Ok`. `shutdown()` does not relabel a
  failed engine as `Closed`, and `cancel()` cannot overwrite `FAILED`.
- **F3 — concurrent join:** `Engine` now owns a `JoinCoordinator` (`Mutex<JoinState>` +
  `Condvar`). The first joiner takes and joins the worker handle outside the lock; every
  other concurrent joiner waits on the shared completion signal until the worker thread has
  actually exited, then observes the same panic/result state. `Drop` delegates to `join()`
  so handle ownership cannot skip waiting. Regression:
  `api::admission_tests::concurrent_join_all_wait_until_worker_exits`.
- **F4 — raw registry handle closed:** `DeviceRegistry` carries an optional
  `Arc<Lifecycle>` binding; `Engine::device_registry()` returns a lifecycle-gated handle
  (including handles obtained while active). Every read/write (`observe_*`, `get`,
  `list`, `rename`, `revoke`, `delete`) rejects `Cancelled`/`Closed`/`Internal` once the
  engine leaves active. `Store::device_registry` is now `pub(crate)` so external callers
  cannot obtain an ungated raw writer; tests use the gated `Engine` handle (or internal
  `Store` unit helpers). Regression:
  `tests/min50_review.rs::public_device_registry_handle_rejects_after_shutdown_and_cancel`.
- **F5/MIN-48 cleanup:** removed `#[allow(dead_code)]` from `minimal/src/main.rs` for `ca`,
  `capture` and `transparent` by compiling `ca`/`capture` only in tests and compiling
  `transparent` only on macOS production (where `sniff.rs` uses `parse_sni`) or tests;
  adapter exports used only by tests are `#[cfg(test)]`. Removed the duplicate
  `MAX_PEEK`/`find_header_end` test helper from `minimal/src/transparent.rs` by exposing the
  engine helpers for reuse. `minimal/src/device_registry.rs` now uses the existing
  `HandoffIdentitySource::as_str` / `HandoffConfidence::as_str` accessors instead of
  duplicating enum matches. One narrow `#[allow(dead_code)] mod gateway_handoff` remains
  with an explanatory comment: `gateway_handoff.rs` is MIN-49-owned and its remaining
  compatibility accessors (`HANDOFF_HEADER`, `VerifiedHandoff::{source_type, client_ip,
  tunnel_addr}`) are now test-only; we deliberately did not edit the MIN-49 runtime file.
- **Reproduction gates:** `crates/proxybot-engine/tests/min50_review.rs` now asserts fixed
  behavior (off-worker blocking provider allows capture/queries and cancel wakes waiters;
  provider panic is contained as `Internal` and engine remains usable; registry rejects
  after close/cancel; no-provider contract). Unit tests add worker panic failed-state
  rejection across query/HAR/write-HAR/registry/join and concurrent join wait behavior.
  Characterization assertions of the buggy behavior were not retained.

## 3.2 Residual F1 follow-up (Web async status boundary + waiter bounds)

Supervisor re-review of `58f2cdc` confirmed F2–F5 but found the remaining async-runtime
block in `minimal/src/web.rs::gateway_status`: the async handler still awaited the
synchronous `state.store.query(GatewayStatus)` directly, so each waiting HTTP request
occupied a Tokio runtime worker (two concurrent requests exhausted a 2-worker runtime and
prevented ordinary `Sources`/capture tasks from being scheduled).

- **Async handler no longer blocks Tokio workers:** `gateway_status` acquires a bounded
  per-WebState pending permit and runs the synchronous Engine query inside
  `tokio::task::spawn_blocking`, awaiting only the join handle in the async handler. The
  provider itself remains on its dedicated off-worker status thread from §3.1.
- **Pending request bound at Web adapter:** a per-`WebState`/`Store` semaphore
  (`MAX_PENDING_GATEWAY_STATUS_REQUESTS = 16`) admits at most 16 pending status requests;
  excess browser polls immediately receive HTTP 503 `"gateway status busy: at most 16
  pending requests"` without spawning another blocking waiter or piling up HTTP tasks.
  The semaphore is keyed by the `Arc<Store>` address and stored in a process-local map, so
  all clones of one WebState share one bound without changing `WebState`'s public fields.
- **Bounded engine waiters + metrics:** `GatewayStatusRuntime` now enforces
  `EngineConfig::gateway_status_waiters` (default
  `DEFAULT_GATEWAY_STATUS_WAITERS = 16`, minimum 1) with an atomic compare-exchange
  reservation around the shared `GatewayFlight`; excess query callers fail immediately with
  `CoreError::Busy { capacity }` (kind `Unavailable`, Web 503) instead of accumulating
  waiters. `EngineMetricsSnapshot` exposes `gateway_status_waiters` and
  `gateway_status_rejected_busy_total`. Cancel/close/failure wake all waiting status
  callers (`Cancelled`/`Closed`/`Internal`) and every waiter decrements its reservation on
  exit, including dropped/failed paths.
- **New regressions:**
  - `minimal::web::tests::gateway_status_waits_do_not_block_tokio_runtime_workers`
    (`#[tokio::test(flavor = "multi_thread", worker_threads = 2)]`): two concurrent
    `gateway_status` handlers wait on a blocked provider while an ordinary task on the same
    2-worker runtime runs a synchronous `Sources` query and capture `record_request`
    within 500 ms; cancel wakes both status requests promptly as 503 and waiter metrics
    return to 0.
  - `minimal::web::tests::gateway_status_pending_requests_are_bounded_and_shutdown_releases_waiters`:
    24 concurrent status requests with `gateway_status_waiters = 4` keep at most 4 engine
    waiters, reject excess requests immediately with 503, and after close all requests
    finish without leaking waiters/permits (waiters return to 0).
  - `min50_review.rs::gateway_status_waiter_bound_rejects_excess_and_cancel_releases_waiters`:
    engine-level waiter cap enforces 2 waiting + 4 `Busy` callers, cancel releases both
    waiters and metrics return to 0.

## 4. Verification (final tree)

| Check | Command | Result |
| --- | --- | --- |
| crates fmt | `cargo fmt --manifest-path crates/Cargo.toml --check` | pass (`evidence/min48/crates-fmt.txt`) |
| crates tests | `cargo test --offline --locked --manifest-path crates/Cargo.toml` | core **2 unit + 18 integration**; engine **29 unit** (4 admission, 2 worker lifecycle, 2 CA, 3 capture authority, 2 transparent helper included) + **5 engine contract + 5 MIN-50 regression + 2 runtime contract**; 0 failed (`crates-test.txt`, `admission-tests.txt`, `min50-review-test.txt`, `runtime-contract-test.txt`) |
| crates clippy | `cargo clippy --offline --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings` | pass (`crates-clippy.txt`) |
| minimal tests | `cargo test --offline --locked --manifest-path minimal/Cargo.toml` | **150 passed, 0 failed, 6 ignored** (MIN-45 baseline 153 passed; 5 helper/authority tests moved into engine, 2 new Web status runtime regressions added, all remaining Lite capture/transparent/WireGuard/Web/parity tests pass) (`minimal-test.txt`) |
| minimal Web status regressions | `cargo test --offline --locked --manifest-path minimal/Cargo.toml gateway_status` | **4 passed** (`minimal-gateway-status-test.txt`): handler UI contract + 2-worker Tokio non-blocking/cancel + 24-request bound/shutdown waiters. |
| minimal clippy | `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings` | pass (`minimal-clippy.txt`) |
| touched minimal adapters fmt | `rustfmt --edition 2021 --config skip_children=true --check minimal/src/{ca,capture,transparent,store,device_registry,web}.rs` | pass (`minimal-adapters-fmt.txt`) |
| minimal full fmt | `cargo fmt --manifest-path minimal/Cargo.toml --check` | exit 1: **pre-existing drift only** in 7 untouched baseline files (`gateway_handoff.rs`, `gateway.rs`, `main.rs`, `maintenance.rs`, `sniff.rs`, `tun_probe.rs`, `wireguard_runtime.rs`); no baseline reformatting in this change (`minimal-fmt-pre-existing.txt`) |
| engine boundary | `sh crates/proxybot-engine/scripts/check-boundary.sh` | `ENGINE BOUNDARY CHECK OK` — engine normal tree excludes Rune/axum/tauri/desktop stack; direct deps on updated allow-list; source has no Rune/axum/tauri/embedded Lite Web asset references; Lite normal tree excludes Rune (`engine-boundary.txt`) |
| core boundary | `sh crates/proxybot-core/scripts/check-boundary.sh` | `BOUNDARY CHECK OK` — core remains serde-only; Lite wires core+engine, no Rune (`core-boundary.txt`) |
| release build | `cargo build --release --locked --offline --manifest-path minimal/Cargo.toml` | pass (`Finished release profile ...`); `proxybot --version` = `proxybot 2.1.1` (`release-build.txt`, `cli-version.txt`) |
| Lite real binary smoke | release `proxybot start --no-open ... --data-dir <temp>` driven by `evidence/min48/lite-runtime-smoke.py` | **27 PASS**, `LITE_RUNTIME_SMOKE_PASS` (`lite-runtime-smoke.txt`): CLI/setup metadata, CA files + `/ca.crt` byte equality, embedded UI + gateway status endpoint, explicit HTTP capture + response body, transparent plain HTTP capture, WebSocket echo + c2s/s2c frame capture, TLS MITM via CONNECT to public `example.com` + body/TLS-host capture, 24 concurrent capture burst, SIGINT exit 0 + all 4 ports released, restart same ports/data dir preserves SQLite history, second SIGINT exit 0 + ports released again. |
| MIN-50 review regressions | `cargo test --offline --locked --manifest-path crates/Cargo.toml --test min50_review` | **5 passed** (`min50-review-test.txt`): blocking provider off-worker capture/query/cancel; provider panic contained as Internal + engine usable; registry handle rejects after close/cancel (including handle obtained pre-close); waiter bound + cancel release; unconfigured status contract. |
| engine runtime integration | `cargo test --offline --locked --manifest-path crates/Cargo.toml --test runtime_contract` | 2 passed (`runtime-contract-test.txt`): hermetic local HTTP + WS capture + shutdown/idempotent shutdown/port release; local TLS MITM (explicit CONNECT + transparent SNI path) with local CA-signed upstream using optional extra root + `signal_shutdown`/`join` + port release + restart preserving history. |
| scope boundary | `git diff --name-only 1a1ec8f -- desktop .github minimal/web minimal/install.sh minimal/uninstall.sh minimal/package.sh minimal/package.ps1 minimal/THIRD_PARTY.md minimal/Cargo.toml <gateway/wireguard runtime files>` | empty (`scope-boundary.txt`) |

Local verification only: no hosted CI run, no physical-device validation, no Windows build,
no tag/Release. The release-binary TLS smoke uses public `https://example.com` for an
upstream certificate trusted by the default webpki roots; the engine TLS integration test is
offline and hermetic with a local CA-signed upstream.

## 5. Evidence manifest

`docs/status/evidence/min48/MANIFEST.sha256` lists SHA-256 hashes for every evidence file
in this directory (test/clippy/fmt/boundary logs, release build, runtime/admission test
logs, real-binary smoke report and smoke driver, scope boundary).

## 6. Residual risks / ownership boundaries

- **Status provider boundary residual:** the provider closure still runs synchronously
  on a detached dedicated status thread per in-flight flight (single-flight per Engine);
  a closure that never returns deliberately does not block worker exit/join, but that one
  status thread remains until the closure returns/process exit. Web status handlers now
  offload their synchronous wait to `spawn_blocking` and bound pending requests to 16 per
  WebState; the engine independently bounds waiters to
  `EngineConfig.gateway_status_waiters` (default 16). A disconnected HTTP client's
  already-started blocking task continues until the provider returns or cancel/close wakes
  it, but the number of such tasks/waiters is bounded by those limits.

1. **Web/CLI/platform hosts remain Lite-owned:** axum/embedded `minimal/web/*` UI, CLI
   parsing, `platform.rs`, maintenance/launchd/sniff/tun-probe and Gateway/WireGuard runtime
   are intentionally outside `proxybot-engine` (Gateway/WireGuard runtime is MIN-49; Web UI
   stays the Lite host adapter).
2. **Handoff crypto stays Lite-owned:** `gateway_handoff.rs` (signing/key-file/in-memory
   registry) content is unchanged; Lite implements the engine's `HandoffProvider` and
   device `VerifiedPeer` boundary in `minimal/src/device_registry.rs`. No Gateway/WireGuard
   runtime modifications. The narrow module-level `#[allow(dead_code)]` on
   `gateway_handoff` remains for four MIN-49-owned compatibility accessors that are only
   test-exercised; editing that MIN-49 runtime file was deliberately avoided.
3. **Reject-not-block policy drops captures under sustained overload:** `CoreError::Busy`
   is returned and capture handlers log a warning while still forwarding the proxied
   traffic; there is no client-facing retry/429 path or UI backpressure indicator yet.
   Metrics are available through `Engine::metrics()`; exposing them via Web/CLI is a future
   integration choice.
4. **HAR export remains a caller-thread path:** `Engine::write_har`/`har_summary` still
   borrow the shared store connection on the caller thread (pre-existing MIN-45 design) and
   are not queued through the bounded worker; no new blocking was added there.
5. **Optional custom upstream roots connector:** used by the local TLS runtime test; it
   builds an HTTP/1 hyper-rustls connector and leaves the default Hudsucker connector
   (empty extra roots) unchanged for Lite. If future production configuration exposes extra
   roots, WebSocket TLS upstream behavior should be reviewed alongside HTTP.
6. **Local-only verification and CI scope:** crates tests/clippy/boundary/release build and
   smoke were run locally offline; `.github/workflows/minimal-ci.yml` path filters and jobs
   were intentionally not changed (release/CI flow boundary), so the crates workspace
   boundary/checks are not yet wired into hosted CI. Windows compilation was not run in this
   worktree (shared engine code is platform-independent and the existing Lite Windows CI
   path remains intact).
7. **Pre-existing minimal fmt drift:** full `cargo fmt --manifest-path minimal/Cargo.toml
   --check` still reports untouched baseline files; new/touched adapter files pass fmt.
8. **MIN-48 closure:** assigned runtime/admission slice is implemented; MIN-48 is not marked
   Done and remains In Progress until supervisor review/merge and any requested follow-up.

## 7. Command reference

```sh
cargo fmt --manifest-path crates/Cargo.toml --check
cargo test --offline --locked --manifest-path crates/Cargo.toml
cargo clippy --offline --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings
cargo test --offline --locked --manifest-path minimal/Cargo.toml
cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings
cargo build --release --locked --offline --manifest-path minimal/Cargo.toml
sh crates/proxybot-core/scripts/check-boundary.sh
sh crates/proxybot-engine/scripts/check-boundary.sh
python3 docs/status/evidence/min48/lite-runtime-smoke.py \
  minimal/target/release/proxybot /tmp/min48-smoke-report.txt
```
