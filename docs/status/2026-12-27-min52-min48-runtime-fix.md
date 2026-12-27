# MIN-52 (PB2-D1b2) — MIN-48 runtime fixes for R1–R4

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-d1b2-runtime-fix` at
  `.agents/worktrees/dsh-pb2-d1b2-runtime-fix`
- **Base:** `main@b37cd0e59e5bea9c7502a04793db59dfd5cb96f9` (includes MIN-48
  `64e4a76`, MIN-48 follow-up `e30eb21`, and F1 follow-up `b37cd0e`).
  No main/push/Linear/tag/Release, cmux MIN-49 worktree, desktop/Rune changes.
- **Status:** production fixes for MIN-51 R1–R4 implemented and verified locally;
  ready for supervisor review.

## 0. Summary of changes

| MIN-51 finding | Fix |
| --- | --- |
| **R1 HIGH** — `CaptureRuntime::shutdown/stop/join/Drop` returned while detached Hudsucker CONNECT/WebSocket tunnels remained open and forwarding. | `CaptureRuntime` now runs all network tasks (proxy + transparent) on a **runtime-owned dedicated Tokio runtime on a supervisor thread**. `shutdown/stop/join` signal, bounded-join the two task handles, then call `Runtime::shutdown_timeout` to abort the detached Hudsucker upgrade/CONNECT tasks; the supervisor thread is joined and the engine worker is shutdown+joined. `Drop` sends the shutdown command, joins the supervisor and tears down the dedicated runtime and engine worker (even without an explicit `shutdown`). |
| **R2 LOW** — `CaMaterial` Debug exposed the CA private key PEM; public API returned key. | `CaMaterial` no longer derives `Debug`/`Clone`; `key_pem` is private and a custom `Debug` prints `key_pem: "<redacted>"`. `cert_pem` remains public; no public key accessor remains. `CaptureRuntime::ca_material()` returns the opaque type. Tests now read the persisted `ca.key` file only where a test upstream needs to sign. |
| **R3 LOW** — SNI accepted CRLF/control/space and was interpolated unchecked; `expect("authority from SNI")`. | New `runtime::transparent::is_valid_sni_hostname` validates ASCII DNS labels (length 1–63, total ≤253, alphanumeric/hyphen, no edge hyphen, no IP literal, optional trailing dot; IDNs use `xn--` punycode). `parse_sni` only returns validated names; `CaptureHandler` also filters invalid rustls SNI. All SNI/Host/authority rewrites use fallible `parse`/`Uri::from_parts`; no SNI `expect` remains. |
| **R4 LOW** — decode cap silently looked complete; body.collect failure forwarded empty body with original headers. | `decode_content` reads at most `DECODE_LIMIT + 1`, returns `(bytes, truncated)`, caps at 4 MiB and marks the flag; request path sets `req_truncated=true` and `req_body_state="truncated"`, response path sets `resp_truncated=true` in `update_response_body`. `capture_body` now returns `Result`; on `body.collect()` failure `handle_request` logs and returns a local **502 Bad Gateway** response without forwarding upstream (fail closed). |

The old MIN-51 characterization tests in `crates/proxybot-engine/tests/min51_review.rs`
were converted to post-fix regression gates, not left asserting the buggy behavior.

## 1. R1 lifecycle details and proof

`crates/proxybot-engine/src/runtime/server.rs`:
- `CaptureRuntime::start` (around 182–245) spawns a named `proxybot-runtime`
  supervisor thread. That thread builds a dedicated multi-thread Tokio runtime named
  `proxybot-runtime-io`, binds both listeners/loads CA/builds the Hudsucker proxy
  and transparent task there, and returns a `StartReply` (addresses, CA cert/key
  material, state, stats) via a oneshot.
- `CaptureRuntime::join` (around 277–326) sends a `ShutdownRequest` and awaits the
  supervisor's reply; the supervisor:
  1. signals the watch shutdown channel;
  2. bounded-awaits the proxy/transparent JoinHandles (`join_network_tasks`);
  3. calls **`runtime.shutdown_timeout(join_timeout)`**, which aborts all async
     tasks owned by the dedicated runtime, including the Hudsucker CONNECT/WebSocket
     tasks spawned via plain `tokio::spawn` and not covered by `ShutdownGuard`;
  4. replies and exits; the caller joins the supervisor thread and then
     `shutdown_engine()` + `join_engine()`.
- `CaptureRuntime::stop` aliases `shutdown`.
- `CaptureRuntime::Drop` (around 328–347) sends a shutdown command, joins the
  supervisor (tears down the network runtime) and calls engine shutdown+join.
- The supervisor thread is joined on `shutdown/join/Drop`; listener ports are released
  only after the dedicated runtime is torn down. Repeated `start` on the same ports/db
  works (existing runtime restart contract and the new tests).

### Regression tests (`crates/proxybot-engine/tests/min51_review.rs`, 8 tests, all pass)

- `shutdown_closes_active_connect_tunnel` — active raw CONNECT tunnel echoes before
  shutdown; after `shutdown` it gets EOF/reset or write error (never bytes), engine
  Closed, proxy port released.
- `shutdown_closes_active_websocket_tunnel` — active WebSocket echo before
  `signal_shutdown` + `join`; after join no frame/bytes are forwarded; both ports
  released.
- `shutdown_closes_idle_transparent_and_partial_http_connections` — idle transparent
  connection and partial HTTP-header connection both close on `shutdown`.
- `drop_closes_active_websocket_tunnel_and_releases_ports` — `drop(runtime)` without
  explicit shutdown closes the active WS tunnel, engine Closed, ports released.
- `start_failure_releases_the_prebound_proxy_listener` — bind failure still releases
  the already-bound explicit proxy listener.
- `runtime_contract` (2 tests) still passes: HTTP/WS capture, TLS MITM explicit +
  transparent, signal/join, idempotent shutdown, port release, restart preserving
  history.

## 2. R2 CA secrecy

`crates/proxybot-engine/src/runtime/ca.rs`:
- `CaMaterial { pub cert_pem: String, key_pem: String }` (key field is private),
  no `Clone`, custom `Debug` with `key_pem: "<redacted>"`.
- `ca::load_or_create` / `ca::issuer` still work internally; no API signature change
  for `load_or_create`, `issuer`, `cert_pem`.
- `CaptureRuntime::ca_cert_pem()` and `CaptureRuntime::ca_material()` remain; callers
  can read the certificate, but no public field/accessor exposes the private key.
- Tests (`runtime_contract.rs`, `minimal/src/wireguard_runtime.rs`) that need to
  construct a test upstream now read `ca.key` from the test temp directory instead of
  using a public key field.
- Regression: `ca_material_debug_is_redacted` asserts Debug has no `PRIVATE KEY` and
  includes the redaction marker; `runtime/ca.rs` unit tests still validate reload,
  permissions and corrupt-key failure.

## 3. R3 SNI validation and fallible authority

`crates/proxybot-engine/src/runtime/transparent.rs`:
- `is_valid_sni_hostname` rejects empty/oversize names, non-ASCII/control/CR/LF/space,
  IP literals, empty labels, labels >63, leading/trailing hyphens; accepts ordinary
  DNS names, subdomains, optional trailing dot, uppercase, single-label `localhost`,
  and `xn--` punycode. `parse_sni` validates the extracted name before returning it.
- `crates/proxybot-engine/src/runtime/capture.rs`: `should_intercept_tls` filters
  invalid rustls SNI; the IP→SNI authority rewrite uses fallible `parse::<Authority>()`
  and `Uri::from_parts`; the Host/authority rewrite uses fallible scheme parsing; no
  `expect("authority from SNI")` / `expect("scheme")` remains in production code.
- The only remaining `expect` in capture is the pre-existing TeeBody mutex poison
  guard, unrelated to client input.
- Regression: 8-test module covers invalid CRLF/space/NUL/empty-label/edge-hyphen
  values and valid DNS/punycode; unit tests in `transparent.rs` cover the same plus
  length/IP checks. Existing `minimal` transparent timeout/WireGuard preamble tests
  (`example.test`, `example.com`) all still pass.

## 4. R4 body capture / decode

`crates/proxybot-engine/src/runtime/capture.rs`:
- `const DECODE_LIMIT: usize = 4 * 1024 * 1024`; `decode_content` reads through a
  helper limited to `DECODE_LIMIT + 1`, returns `(Vec<u8>, truncated)` and truncates
  the output to 4 MiB. Callers mark request `req_truncated`/`req_body_state="truncated"`
  or response `resp_truncated=true` when the decode flag is set.
- `capture_body` returns `Result<(Body, Option<Vec<u8>>, bool, &'static str), String>`.
  On `body.collect()` error, `handle_request` logs the error and returns a local
  `502 Bad Gateway` (`"request body capture failed"`) rather than forwarding
  `Body::empty()` with the original headers.
- Tests:
  - `capture.rs::decode_content_marks_the_4_mib_cap_as_truncated` (gzip expansion
    over 4 MiB + small complete gzip).
  - `capture.rs::capture_body_collect_error_returns_err_instead_of_empty_body`
    (error-injected `Body::from_stream`).
  - `min51_review::request_body_collect_error_fails_closed_without_upstream_connection`
    (real proxy client sends partial body then closes; upstream listener is never
    contacted).
  - Existing MIN-46/50 capture/body tests still pass.

## 5. Compatibility and scope

- MIN-48/50 behaviors preserved: bounded admission and metrics, off-worker gateway
  status, worker supervision, typed handoff, CA file paths/permissions, transparent
  timeouts/limits, WS/TLS capture, Web/SSE/DB/CLI contracts, runtime restart.
- `minimal/src/wireguard_runtime.rs` changed only inside test modules to read the
  persisted `ca.key`; no production minimal/web/CLI/gateway code changed.
- No `.github`, `desktop`, Rune, release/install/package, or cmux MIN-49 worktree
  changes. `git diff --name-only` against `b37cd0e` is limited to the four runtime
  source files, the two test files and the new report/evidence.
- Public API compatibility: all `CaptureRuntime` public methods and `RuntimeConfig`
  fields/signatures are preserved. `CaMaterial` intentionally becomes opaque for
  private-key access (R2 requirement); `cert_pem` and `CaptureRuntime::ca_cert_pem()`
  remain.

## 6. Gates and evidence

Evidence: `docs/status/evidence/min52/` (`MANIFEST.sha256` there).

| Check | Result |
| --- | --- |
| `cargo test --locked --manifest-path crates/Cargo.toml` | **exit 0**: core 2 unit + 18 integration, engine 32 unit + 5 engine_contract + 5 min50_review + 8 min51_review + 2 runtime_contract, 0 failed |
| `cargo test --locked --manifest-path minimal/Cargo.toml` | **150 passed, 0 failed, 6 ignored** |
| `cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings` | exit 0 |
| `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets --no-deps -- -D warnings` | exit 0 |
| `cargo fmt --manifest-path crates/Cargo.toml --check` | exit 0 |
| `cargo build --release --locked --manifest-path minimal/Cargo.toml` | exit 0 |
| MIN-48 Lite release smoke (`lite-runtime-smoke.py`, final release binary) | **27 PASS**, `LITE_RUNTIME_SMOKE_PASS` (HTTP/WS/TLS capture, burst, SIGINT, ports, restart) |
| engine/core boundary scripts | exit 0 each |
| `minimal` full `cargo fmt --check` | exit 1 — **pre-existing** 7-file drift (gateway_handoff, gateway, main, maintenance, sniff, tun_probe, wireguard_runtime; 75 hunks); untouched baseline, our inserted test lines are formatted and not in the diff |
| Intel Mac `x86_64-apple-darwin` cargo check (core+engine) | exit 0 |
| Windows `x86_64-pc-windows-msvc` cargo check | core PASS; full core+engine check blocked in native C dependency build (`zstd-sys`/`ring` headers missing; no Rust engine compile reached) |

## 7. Residual risks / unverified

- **Lifecycle timeout boundary:** `shutdown_timeout(join_timeout)` bounds the
  dedicated network runtime teardown. A Tokio task blocked in a synchronous engine
  call may not stop until that call returns; the supervisor still proceeds to engine
  shutdown/join (which rejects/stops that call), but the caller's wait has the same
  join_timeout bound. No background network forwarding remains after the dedicated
  runtime shutdown in all tested paths.
- **Drop blocks** on supervisor and engine join (bounded by join_timeout + engine
  in-flight work); this is intentional to satisfy R1, unlike the previous
  signal-only Drop.
- **SNI policy:** strict hostname validation intentionally rejects IP literals,
  underscore labels, non-ASCII (non-punycode) and malformed names. Valid DNS names
  and punycode `xn--` labels are preserved; unusual non-compliant clients now get a
  protocol rejection rather than unsafe interpolation.
- **Body capture semantics:** decode cap is still 4 MiB (inspector limit); bodies
  over it are now marked truncated rather than falsely complete. Request body read
  errors now return a local 502; they are not forwarded. Request bodies with chunked
  transfer encoding / >MAX_BODY_BYTES remain `unavailable` by design (pre-existing).
- **Platform:** Windows Rust engine compile not verified because this host lacks
  Windows SDK C headers; Intel Mac check passed. No real Windows runtime/minimal check
  or full Windows release build in this review.
- **MIN-50 F1–F5 status:** current main already includes MIN-50 follow-up fixes;
  this patch does not rework those beyond preserving them and fixing R1–R4. No claim
  is made about unrelated gateway/WireGuard production behavior.
- No production deployment/release action was taken; supervisor review is pending.
