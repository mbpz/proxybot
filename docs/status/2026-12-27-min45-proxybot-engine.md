# MIN-45 (PB2-D1b) — `proxybot-engine` runtime extraction and Lite adapter wiring

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d1-engine` at `.agents/worktrees/claude-pb2-d1-engine`
- **Base:** `origin/main@eda54c5` (MIN-46 parity hardening). Development started from
  `main@48950cc`; the first WIP slice was rebased onto `eda54c5` and all MIN-46 fixes/tests
  were preserved (see §1 and §2.2).
- **Status:** usable engine owning slice wired into Lite; MIN-45 remains **in progress** for
  the unmigrated runtime assets listed in §5. No main push, Linear state change, tag,
  Release, desktop/Rune change or Rune dependency.
- **Delivery commit:** the commit that adds this file (SHA reported to the supervisor).

## 0. Result

`crates/proxybot-engine` is a real shared runtime crate in the `crates/` workspace. It now
owns the Lite-compatible SQLite store/schema/migrations, device identity registry, app
rules runtime, capture event bus and a typed command/query/event API with cooperative
cancel/shutdown/join lifecycle. `minimal/` depends on `proxybot-core` and
`proxybot-engine` on its normal/release edge and delegates through thin adapters while
preserving CLI/Web/JSON/SQLite/identity behavior.

- crates tests: `proxybot-core` **2 + 18 passed**; `proxybot-engine` **16 unit + 5
  integration passed**.
- minimal tests: **153 passed, 0 failed, 6 ignored** (150 baseline at `48950cc`, minus 13
  store/registry unit tests moved into engine, plus all 16 MIN-46 parity tests retained).
- clippy `-D warnings` passes for both workspaces.
- boundary gates pass: core normal tree remains `serde`-only; engine normal tree has no
  Rune/axum/hudsucker/hyper/desktop stack; minimal release-edge tree wires
  `proxybot-core` + `proxybot-engine` and excludes Rune.
- CLI/Web/proxy/SSE smoke passed with the engine-backed binary (see §4).
- `minimal/web/*` embedded assets, `install.sh`/`uninstall.sh`/`package.sh`/`package.ps1`,
  maintenance/launchd code and `.github/` release/CI files are unchanged. The embedded
  default rules asset moved to `crates/proxybot-engine/rules/apps.yaml` with identical
  SHA-256 (`c05a5cab…79c283`).

## 1. Baseline recorded before changes (main@48950cc)

| Check | Result |
| --- | --- |
| `cargo test --locked --manifest-path minimal/Cargo.toml` | 150 passed, 0 failed, 6 ignored |
| `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings` | pass |
| `cargo test --locked --manifest-path crates/Cargo.toml` | core 2 unit + 17 integration pass |
| `cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings` | pass |
| `sh crates/proxybot-core/scripts/check-boundary.sh` | OK (Lite untouched, core serde-only) |
| CLI/Web smoke | `proxybot --version` = 2.1.1; web endpoints reachable; rules path/version captured |

The worktree was then rebased onto `origin/main@eda54c5` (MIN-46). MIN-46 fixes are kept:
`CoreError::RequestNotFound` = `request not found`, `InvalidRules` display prefix
`invalid rules: `, reachable `Internal`, `RulesDocument::classify`, `TLS_HOSTS_LIMIT`, and
all 16 differential tests in `minimal/src/core_parity_tests.rs` plus the `gateway_ui`/`web`
parity test modules. The parity harness was adapted only to the new engine-backed Lite
construction/API (core types, engine config, `CoreError` status mapping); no assertion was
weakened or removed.

## 2. New crate: `crates/proxybot-engine`

Dependencies: `proxybot-core`, `anyhow`, `rusqlite` (bundled), `tokio` (`sync` only),
`aws-lc-rs`, `serde`, `serde_json`, `serde_yaml`, `base64`, `tracing`.
No Rune, axum, Web UI types, Hudsucker, or embedded frontend. See
`crates/proxybot-engine/README.md` and `scripts/check-boundary.sh`.

### 2.1 Owned runtime assets (real code moved, not wrappers)

| Asset | Engine module | Notes |
| --- | --- | --- |
| SQLite schema + additive migrations (requests, ws_frames, tls_attempts, devices hook) | `store.rs`, `device_registry.rs` | Exact Lite SQL; `PRAGMA user_version` stays 0; old DBs migrate forward; engine integration test compares `PRAGMA table_info` to core `LITE_SCHEMA_TABLES`. |
| Request persistence/read model | `store.rs` | Insert/retention (`MAX_ROWS=5000`), detail/body view/body-state normalization, sources, clear; core `RequestSummary/RequestDetail/BodyView/ListFilter/PageCursor/RequestPage/SourceGroups` used directly. |
| Filter SQL twin + cursor pagination | `store.rs` | WHERE builder consumes core `ListFilter` normalized accessors; order/keyset semantics unchanged; engine tests compare SQL results to core predicate and cursor pages. |
| HAR export/streaming | `store.rs`, `api.rs` | All streaming/batching/row-limit/truncation metadata preserved; Lite package version injected via `EngineConfig.app_version` so HAR creator version stays `2.1.1`. |
| WS/TLS observability | `store.rs` | Persistence, 20k retention, `TLS_HOSTS_LIMIT` from core, core `WsHost/WsFrameRecord/TlsHost`. |
| Device identity registry | `device_registry.rs` | Identity keys (`wireguard_identity_key`, `tun_identity_key`), validation/limits/errors from core; confirmed/inferred/unknown/revoked semantics; delete unlinks request history; adapter trait `VerifiedPeer`. |
| App classification rules | `rules.rs` | YAML parse/to_yaml/ensure/load/save + classification delegating to core `RulesDocument::classify`; default asset moved with identical bytes. |
| Typed command/query/event API + lifecycle | `api.rs` | Worker thread owns store; core `Query/Command/QueryResponse/CommandResult/EventEnvelope`; `CoreError` mapping; `cancel`/`shutdown`/`join`; capture record methods emit typed events. |

Engine events (`EventEnvelope::Request` / `EventEnvelope::Ws`) carry only request summary
metadata / WS host — never headers, bodies, cookies or tokens; covered by engine integration
test `events_are_typed_filtered_and_never_carry_headers_or_bodies`.

### 2.2 Core contract additions needed for the engine (MIN-46 fixes kept)

- `CoreError`: added `Cancelled`, `Closed`, `CoreErrorKind::Unavailable`; kept MIN-46
  `Internal`, `RequestNotFound` display, `InvalidRules` prefix, `InvalidLimit` display.
- `ListFilter`: normalized accessors (`q_value`, `app_value`, …) made public so SQL twin and
  live predicate share one normalization.
- `PeerContext`: added `unknown`, `inferred_source_ip`, `wireguard_transport_confirmed`,
  `with_display_name` constructors (moved from Lite).
- `RulesDocument::classify` (MIN-46) is now the single classifier implementation; engine
  delegates to it.
- `TLS_HOSTS_LIMIT` (MIN-46) is used by engine SQL.

## 3. Minimal adapter wiring

| Lite module | Change |
| --- | --- |
| `store.rs` | Thin `Store(Engine)` wrapper; `open` injects `env!("CARGO_PKG_VERSION")`; re-exports core DTOs/constants + engine HAR/capture types; Deref to engine. |
| `device_registry.rs` | Re-exports core identity types/engine registry; implements `VerifiedPeer` for `VerifiedHandoff` (one-way boundary conversion). |
| `rules.rs` | Re-exports engine `Rules`/`DEFAULT_RULES_YAML` and core `AppRule/RulesDocument`; default asset now lives in engine crate. |
| `capture.rs` | CaptureState no longer owns an event channel; `record_request`/`record_ws_frame` emit typed engine events; TLS attempts/response-body updates/registry observation go through engine. |
| `web.rs` | Endpoints route through typed `Query`/`Command`; `SetupInfo` is core; error bodies/statuses mapped from `CoreErrorKind`; headers/status/rules constants from core; SSE subscribes to engine events and uses `EventEnvelope::passes_filter`. |
| `gateway_transport.rs` | Duplicate transport-neutral DTOs removed; re-exports core `GatewaySnapshot/TrafficPolicy/TrafficObservability/PeerContext/...`; one-way `peer_context_from_handoff`. |
| `gateway_ui.rs` / `wireguard_runtime.rs` | DTO views/constants re-exported from core; status collection feeds core `GatewayUiStatus::from_snapshot`/`normalize_snapshot_freshness`/freshness helpers; WireGuard counters build core `TrafficObservability::wireguard(counters, health, ts)`. |
| `gateway_handoff.rs` | `PeerIdentity` now re-exports the core type; handoff `PeerContext` remains the typed wire/handoff input and converts one-way at the transport boundary. |
| `main.rs` | Builds `EngineConfig` with setup + gateway-status provider + event capacity; opens engine-backed store; shutdown/join on exit. |
| `core_parity_tests.rs` / parity tests | Retained and adapted to core DTOs/engine-backed Lite handlers/engine config; all MIN-46 assertions preserved. |

SQLite compatibility: schema SQL/migrations unchanged; existing WAL DB opens without
`user_version` change; legacy DB without `devices`/`req_body_state` migrates and old rows
remain queryable (engine tests). Identity semantics (public-key stable WireGuard, TUN
source IP scoped by network/instance/generation, unknown never creates device, revoked
stays reserved, delete unlinks history) preserved and tested in engine + Lite parity tests.

## 4. Verification (final tree)

| Check | Command | Result |
| --- | --- | --- |
| crates tests | `cargo test --locked --manifest-path crates/Cargo.toml` | core 2 + 18 pass; engine 16 unit + 5 integration pass; doc-tests 0 |
| minimal tests | `cargo test --locked --manifest-path minimal/Cargo.toml` | **153 passed, 0 failed, 6 ignored** |
| crates clippy | `cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings` | pass |
| minimal clippy | `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings` | pass |
| crates fmt | `cargo fmt --manifest-path crates/Cargo.toml --check` | pass |
| touched minimal fmt | `rustfmt --edition 2021 --check` on `core_parity_tests.rs`, `gateway_ui.rs`, `web.rs`, `gateway_transport.rs`, `store.rs`, `device_registry.rs`, `rules.rs` | pass |
| minimal full fmt | `cargo fmt --manifest-path minimal/Cargo.toml --check` | **exit 1, pre-existing drift only** in 9 untouched baseline files (`ca`, `capture`, `gateway_handoff`, `gateway`, `main`, `maintenance`, `sniff`, `tun_probe`, `wireguard_runtime`); not reformatted here |
| core boundary | `sh crates/proxybot-core/scripts/check-boundary.sh` | `BOUNDARY CHECK OK` (core `serde`-only; Lite wires core+engine, no Rune) |
| engine boundary | `sh crates/proxybot-engine/scripts/check-boundary.sh` | `ENGINE BOUNDARY CHECK OK` (no Rune/axum/hudsucker/desktop; direct deps allow-list; Lite no Rune) |
| release build | `cargo build --release --locked --manifest-path minimal/Cargo.toml` | pass (`Finished release profile ... in 25.05s`); release binary `proxybot 2.1.1`; release graph wires proxybot-core/engine, no Rune |
| CLI/Web/proxy/SSE smoke | engine-backed debug binary + local upstream | 3 proxied HTTP 200 captures; `/api/setup`, `/api/requests` host filter + cursor page 1/next page, invalid cursor 400 `invalid cursor`, `/api/devices`, `/api/gateway/status`, `/api/ws/hosts`, `/api/tls/hosts`, `/api/registry/devices`, `/api/rules` GET/PUT valid 200 `rules updated`/invalid 400 `invalid rules: parse rules YAML`, `/api/clear` 204 empty, live `/api/stream` typed request event + host-mismatch filtered SSE emits no request — assertions passed |
| asset/release-line check | `git diff --name-only eda54c5 -- desktop .github minimal/web minimal/install.sh minimal/uninstall.sh minimal/package.sh minimal/package.ps1 minimal/src/maintenance.rs minimal/src/launchd.rs minimal/THIRD_PARTY.md` | empty (unchanged) |

## 5. Explicit MIN-45 remaining checklist / residual risks

This issue is **not marked Done**; the following runtime assets remain in the Lite binary and
are not yet engine-owned:

1. **Proxy/capture listeners & CA:** `minimal/src/ca.rs` (CA creation/load), Hudsucker
   proxy composition and `CaptureHandler` HTTP/WS body capture/tee (`capture.rs`,
   `main.rs`), `transparent.rs` adapter, `sniff.rs`, `tun_probe.rs`.
   Engine owns persistence/events/identity observation only.
2. **Gateway/WireGuard runtime:** `gateway.rs`, `gateway_run.rs`, `gateway_transport.rs`
   backends/process/launchd/pf handling, `gateway_handoff.rs` signing/key file/in-memory
   registry, `wireguard_runtime.rs` data plane, `wireguard_daemon.rs`, `wireguard_peer.rs`,
   `singbox_config.rs`, `launchd.rs`, `maintenance.rs`. DTO contracts and pure projections
   are shared via core; platform status collection stays in `gateway_ui.rs`.
3. **CLI/Web host shell:** clap CLI parsing/commands (`main.rs`), `platform.rs`, embedded
   Web UI HTML/JS (`minimal/web/*`), install/update/uninstall/package scripts/workflows.
4. **Engine lifecycle nuance:** `cancel`/`shutdown` are cooperative — an in-flight SQLite
   operation finishes, queued/new work is rejected with `CoreError::Cancelled`/`Closed`,
   and `join` waits worker exit. HAR export streams on the caller thread using the same
   shared SQLite connection (because the borrowed `Write` sink cannot cross the worker
   queue); it still checks engine state before starting and remains the only writer path.
5. **HAR/compat shims:** Lite adapter/parity compatibility aliases on `Engine`
   (`insert`, `list_page`, `detail`, `sources`, `insert_ws_frame`, `ws_hosts`, `ws_frames`,
   `insert_tls_attempt`, `tls_hosts`, `device_registry`) delegate to typed worker/registry
   paths; production Web uses typed `query`/`execute`, capture uses `record_*`. Future
   engine cleanup can trim these aliases if parity tests move fully to typed API.
6. **MIN-46 parity tests** run in the real Lite test binary and select the same shared
   types for both sides in several DTO cases; they remain as regression guards for
   JSON/error/limit/classification behavior, not as differential evidence of two independent
   implementations after D1b extraction.
7. **D1 hard gate:** no clean git-source Rune/desktop build was attempted or bypassed with a
   fake environment; desktop/Rune trees remain untouched.

## 6. Command reference

```sh
cargo fmt --manifest-path crates/Cargo.toml --check
cargo test --locked --manifest-path crates/Cargo.toml
cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path minimal/Cargo.toml
cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings
cargo build --release --locked --manifest-path minimal/Cargo.toml
sh crates/proxybot-core/scripts/check-boundary.sh
sh crates/proxybot-engine/scripts/check-boundary.sh
```
