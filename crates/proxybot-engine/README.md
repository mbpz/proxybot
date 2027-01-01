<p align="center">
  <img src="../../brand/ProxyBot.svg" width="104" height="104" alt="ProxyBot logo">
</p>

# proxybot-engine

Shared UI-free ProxyBot runtime (PB2-D1b / MIN-45, MIN-48, MIN-49, MIN-39). Owns the
Lite-compatible SQLite store/schema/migrations (now including additive schema-generation
negotiation and transactional forward migration), OS-backed single-writer profile lease
and strictly validated atomic discovery metadata (`profile.rs`), device identity registry, app
classification rules, capture event bus, bounded-admission typed command/query API with
cooperative cancel/shutdown/join lifecycle, the CA lifecycle, Hudsucker capture proxy
(HTTP/WS/TLS body capture), transparent adapter listener and capture runtime
start/stop/shutdown/join/port cleanup, plus the shared Gateway runtime:
authenticated handoff key/signing registry, WireGuard peer/key/state manager, native
WireGuard data plane, sing-box config builder, transport backends, supervisor/recovery,
launchd/pf integration and read-only status collection.

Gateway platform boundary (MIN-49): `gateway::{handoff, wireguard_peer,
singbox_config, ui}` compile on all platforms (with `ui::current_status` reporting
unsupported outside macOS); `gateway::{run, launchd, pf, transport,
wireguard_runtime, wireguard_daemon}` are compiled only under
`#[cfg(target_os = "macos")]`. `libc` is a Unix-only dependency (profile no-follow/owner
checks plus existing macOS Gateway code). No fabricated Windows Gateway support exists;
CLI parsing (`clap`), Web UI, install/update/uninstall flows,
platform shim injection, sniff/tun-probe and embedded assets stay in `minimal/`.

Host executable injection / typed outcomes: reusable engine start/install/daemon paths
never call `std::env::current_exe`. Hosts inject a `host_program` (Lite passes its own
`proxybot` executable; other frontends can pass a bound CLI sidecar) via
`gateway::run::StartOptions` / `SingBoxOptions.host_program` / explicit
`launchd::install(program, ..)` and `wireguard_daemon::start_detached(program, ..)`
arguments. The engine returns typed outcomes (`GatewayStartOutcome`,
`GatewayStopOutcome`, `GatewayStatusReport`, `Launchd*Outcome`,
`WireGuardStartOutcome`/`WireGuardStopOutcome`/`WireGuardDaemonStatus`, `Pf*Outcome`)
and never prints CLI text on these paths; the minimal CLI adapters format and print the
human output. Command/plist builders (`supervisor_command`, `render_plist`,
`daemon_command`) are public and unit-tested for injected paths/argv compatibility.

It depends on `proxybot-core` for domain DTOs/contracts and on UI-free runtime-only
crates (`rusqlite`, Tokio, `aws-lc-rs`, Hudsucker/hyper-rustls/webpki-roots,
http-body-util/flate2/brotli, boringtun/smoltcp/qrcode/zeroize, YAML/JSON/base64/tracing).
It must never depend on Rune, axum/Web UI types, clap CLI parsing, or the embedded Lite
frontend. The permitted direct dependencies (including Unix-only `libc`) are pinned by
`scripts/check-boundary.sh`.

Profile lease/discovery/schema (MIN-39): `ProfileLease` acquires an OS advisory exclusive
lock (`profile.lock`) before any migration/SQLite open, CA work or listener bind, and is
retained by engine/runtime handles until shutdown/join completes. The capture-runtime
supervisor also owns an independent lease clone and `RuntimeStart` carries it through
network-runtime teardown, so cancelling `CaptureRuntime::start` (including during CA load
or listener startup) cannot release the lock while runtime work is still active.
`profile.json` is
atomically published non-sensitive metadata (version, PID + process-start hint, random
startup `instance_id`, profile hash, capabilities, schema generation, loopback UI URL and
ports; never tokens/private keys/peer config), strictly validated against symlinks,
ownership/mode `0600`, unknown/secret fields, size and profile hash. Schema generation is
stored in the additive `proxybot_schema_meta` table (`generation`, `min_reader`,
`max_writer`) while keeping `PRAGMA user_version = 0` and the exact four-table
`proxybot_core::LITE_SCHEMA_TABLES` baseline for MIN-46 parity. Newer/incompatible or
malformed schemas are rejected read-only before any write; legacy databases migrate
forward in one transaction and failures roll back preserving data. On Unix the profile
helpers require Rust's std file-locking API (`File::try_lock`, stable since 1.89; CI uses
stable Rust). See `docs/profile-lease-protocol.md` and
`docs/status/2026-12-27-min39-profile.md`. Published older binaries cannot retroactively
enforce schema negotiation; new engine/Lite binaries and Web startup do.

Bounded admission: `EngineConfig::request_capacity` (default 1024) bounds the worker
queue. Callers use non-blocking `try_send`, so a full queue rejects immediately with
`CoreError::Busy { capacity }` (kind `Unavailable`) instead of accumulating unbounded
capture work. `Engine::metrics()` exposes queue depth, in-flight work, peak depth,
admitted/completed/aborted counts and busy/unavailable rejections. Cancel/close state
is atomic and never blocks on a full queue; queued requests are rejected with
`CoreError::Cancelled` / `Closed` on worker drain.

Lifecycle hardening (MIN-50 follow-up): the `GatewayStatus` provider runs on a
dedicated off-worker status boundary (single-flight invocation, panic-contained,
cancel-aware) so slow platform probing never starves capture/query. Its concurrent waiter
count is bounded by `EngineConfig::gateway_status_waiters` (default 16; excess callers get
`CoreError::Busy`) and exposed through `EngineMetricsSnapshot.gateway_status_waiters` /
`gateway_status_rejected_busy_total`. Lite's async `/api/gateway/status` handler also
awaits the synchronous query via `spawn_blocking` and bounds pending Web requests to 16
per WebState (excess polls get HTTP 503 immediately). Worker panics are caught, transition
to a terminal failed state (`CoreError::Internal`) and reject all typed/HAR/lifecycle-gated
registry paths consistently. Concurrent `join()` callers all wait on a shared completion
signal for real worker exit; `Engine::device_registry()` returns a lifecycle-gated handle
(the raw `Store` accessor is crate-private).

`minimal/` consumes this crate through thin adapters (`store.rs`, `device_registry.rs`,
`rules.rs`, `capture.rs`, `ca.rs`, `transparent.rs`, `web.rs`, `gateway_*.rs`). The
Lite adapter implements `HandoffProvider` for its authenticated `HandoffRuntime` and
injects setup/gateway-status/CA paths into `RuntimeConfig`; axum/static Web UI and
Gateway/WireGuard runtime stay outside the engine (MIN-49 owns Gateway/WireGuard).
See `docs/status/2026-12-27-min45-proxybot-engine.md`,
`docs/status/2026-12-27-min48-engine-runtime-admission.md` and
`docs/status/2026-12-27-min49-gateway-runtime.md` for owned assets, migrated vs platform
remainder and verification evidence.

```sh
cargo fmt --manifest-path crates/Cargo.toml --check
cargo test --locked --manifest-path crates/Cargo.toml
cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings
sh crates/proxybot-engine/scripts/check-boundary.sh
sh crates/proxybot-core/scripts/check-boundary.sh
```
