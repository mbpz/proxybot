# MIN-44 (PB2-D1a) — `proxybot-core` domain boundary and Lite behavior baseline

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-d1-core` at `.agents/worktrees/dsh-pb2-d1-core`
- **Base:** `origin/main` `51204db` (assignment). Main advanced during the pause to
  `ee6f963` with D0-only changes; this worktree was rebased onto `ee6f963`.
  `git diff 51204db..ee6f963 -- minimal` is empty, so `minimal/` at both points is
  byte-identical and the baseline below applies to both.
- **Status:** implemented, gates green for the new crate; `minimal/` untouched.
  Delivery commit is the commit that adds this file (SHA reported to the supervisor).
- **MIN-46 hardening update (2026-12-27):** `minimal/Cargo.toml` now has a test-only
  `proxybot-core` dev-dependency for the differential/parity harness; the normal/release
  dependency tree still excludes it and no production Lite code imports core. Boundary
  wording below describes the original MIN-44 state; see
  [`2026-12-27-min46-proxybot-core-drift-audit.md`](2026-12-27-min46-proxybot-core-drift-audit.md).

## 0. Result

Added the standalone `crates/` workspace with one UI-free library crate,
`crates/proxybot-core` (normal dependency: `serde` only; `serde_json` is a dev-dependency
for golden tests). It carries the domain DTOs, error classes, command/query/event
vocabulary and Lite behavior contracts listed in MIN-44. **19 tests pass** (2 unit + 17
integration), `cargo check --locked`, `cargo fmt --check`, `cargo clippy --all-targets --
-D warnings` and the dependency/source boundary gate all pass.

The Lite `minimal/` tree, its `Cargo.toml`/`Cargo.lock`, its dependency graph, and the
release/CI workflows were **not modified**. There is no Rune, axum, Tokio, SQLite or
filesystem/socket use in the core crate. Runtime/engine extraction and wiring `minimal/`
to the shared layer remain PB2-D1b (MIN-45) scope.

## 1. Baseline recorded before adding the crate

Artifacts: `docs/status/evidence/min44/baseline-*` (all raw command output kept;
`baseline-meta.txt` has exit codes).

| Check | Command | Result |
| --- | --- | --- |
| Rustfmt (Lite) | `cargo fmt --manifest-path minimal/Cargo.toml --check` | **exit 1, pre-existing** — 106 diff hunks across 10 files in `minimal/src` (e.g. `ca.rs`, `capture.rs`, `store.rs`). Not fixed: D1a does not touch `minimal/`. |
| Tests (sandboxed) | `cargo test --locked --manifest-path minimal/Cargo.toml` | 149 passed, **1 failed**, 6 ignored. Failure: `wireguard_daemon::tests::stop_does_not_signal_a_reused_or_foreign_pid` could not run `/bin/ps` (`Operation not permitted`) under the agent's workspace sandbox. |
| Tests (full access, same tree) | same command with `ps` permitted | **150 passed, 0 failed, 6 ignored** — exit 0. The one failure above is environment-only, not a source failure. |
| Clippy (Lite) | `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets --no-deps -- -D warnings` | exit 0 |
| Dependency tree (Lite) | `cargo tree --locked --manifest-path minimal/Cargo.toml` | exit 0, 582 lines saved (`baseline-cargo-tree.txt`) |
| CLI smoke | `proxybot --version`, `proxybot list` | exit 0 (`baseline-cli-version.txt`, `baseline-cli-list.txt`) |
| Web/proxy smoke | isolated data dir `/tmp/pb2-d1-smoke`, ports 18088/18089/18899/18090, `start --no-open` | server up; a request proxied through `127.0.0.1:18088` → HTTP 200; `/api/setup`, `/api/requests`, `/api/devices`, `/api/gateway/status`, `/api/ws/hosts`, `/api/tls/hosts`, `/api/registry/devices`, `/api/rules`, `/`, `/ca.crt` all reachable and captured (`baseline-web-*.json`, `baseline-web-rules.yaml`, exit codes in `baseline-meta.txt`) |

Recorded baseline files used later as golden fixtures (copied verbatim to
`crates/proxybot-core/tests/fixtures/`): `/api/setup`, a one-row `/api/requests` page,
`/api/devices` source groups, `/api/gateway/status` empty status, `/api/ws/hosts`,
`/api/tls/hosts`, `/api/registry/devices`, plus the `history.sqlite` table/column
snapshot (SQLite `user_version` is `0`; Lite uses additive migrations).

## 2. New workspace/crate boundary

```
crates/
  Cargo.toml                 # separate workspace; members = ["proxybot-core"]
  Cargo.lock                 # 12 packages incl. dev-only serde_json and deps
  proxybot-core/
    Cargo.toml               # dependencies: serde derive; dev: serde_json
    src/{lib,error,identity,traffic,gateway,request,observability,api,contract,schema}.rs
    tests/contract.rs        # 17 integration contract/golden tests
    tests/fixtures/*.json    # captured Lite API responses + behavior baselines
    scripts/check-boundary.sh
```

`minimal/` keeps its own standalone workspace; no `[workspace]` at repo root was added
and `minimal/Cargo.toml`/`minimal/Cargo.lock` are unchanged.

### Modules / contract surface

| Module | Contents (all pure, serde DTOs) |
| --- | --- |
| `error` | `CoreError` + `CoreErrorKind` (`InvalidInput`/`NotFound`/`Conflict`/`Unsupported`) with Lite wire wording (`invalid cursor`, `device not found: …`, `display name already in use: …`, list/HAR limit/rule errors) |
| `identity` | `IdentitySource` (`unknown`/`tun_source_ip`/`wireguard_peer`), `Confidence` (`unknown`/`inferred`/`confirmed`), `PeerIdentity`, `DeviceTransport`, `DeviceStatus`, `DeviceRecord`, `DeviceResolution`, 64/1024-char display-name/notes validation, WireGuard public-key and TUN source-IP identity keys |
| `traffic` | `TrafficPolicy`, `TrafficHandling`, `TrafficInspection`, `TrafficPathPolicy`, `TransportTrafficPolicy::singbox`/`wireguard`, `TrafficCounters` (all `Option<u64>`, `None` = unknown, never zero), `TrafficCountersStatus`, `TrafficObservability` including truthful SingBox/WireGuard constructors and stale downgrade |
| `gateway` | `TransportId`, `Capability`/`TransportCapabilities`, `GatewayHealth`, `GatewayLifecycleSnapshot`, `GatewayRecoverySnapshot`, `PeerContext`, `GatewaySnapshot`, `GatewayStatus`, `PreflightReport`; `/api/gateway/status` view family (`GatewayUiStatus`, policy/counters/peer/lifecycle/recovery/timeline/requested-policy views) with pure `from_snapshot`, `peer_is_online`, stale normalization and unsupported/empty status helpers |
| `request` | `RequestSummary`, `RequestDetail`, `BodyView`, `ListFilter` with Lite's `matches`/`is_empty`, `PageCursor` (`ts:id`), `RequestPage::from_newest_first`, `SourceSummary`/`SourceGroups`, retention/body/page limits |
| `observability` | `WsHost`, `WsFrameRecord`, `TlsHost`, WS limit clamp (default 500 → 1..=2000), 20k observability retention constant |
| `api` | `SetupInfo`, `CaCertificate` + existing `/ca.crt` headers, `RenameDeviceRequest`, `DeleteDeviceResponse`, `AppRule`/`RulesDocument`, clear/rules constants |
| `contract` | `Query`, `Command`, `QueryResponse`, `CommandResult`, `EventEnvelope` (`{"type":"request","request":…}` / `{"type":"ws","host":…}`), SSE `passes_filter`; `web_route()` maps each to the existing endpoint |
| `schema` | `CORE_SCHEMA_VERSION = 1`, `LITE_SQLITE_USER_VERSION = 0`, exact four-table/column baseline (`devices`, `requests`, `tls_attempts`, `ws_frames`), `REQ_BODY_STATES` |

## 3. Contract tests and golden fixtures

`cargo test --locked --manifest-path crates/Cargo.toml` → 2 unit + 17 integration tests
pass, 0 failed (`core-test.txt`).

Fixtures under `crates/proxybot-core/tests/fixtures/`:

- `lite-api-setup.json`, `lite-api-requests-page.json`, `lite-api-source-groups.json`,
  `lite-api-gateway-status.json`, `lite-api-ws-hosts.json`, `lite-api-tls-hosts.json`,
  `lite-api-device-registry.json`: **verbatim responses captured from the running Lite
  server** in the baseline smoke. Tests deserialize each into the core DTO and require
  reserialization to equal the captured JSON.
- `lite-sqlite-schema.json`: `PRAGMA table_info` snapshot from the smoke
  `history.sqlite`; test asserts the declared baseline tables/columns and user version.
- `device-records.json`: golden serializer matrices for a confirmed WireGuard record, an
  inferred TUN record and a revoked confirmed record (unknown handoffs resolve to
  `DeviceResolution::Unknown` and create no record).
- `list-filter-cases.json`: 4 captured-style rows and 19 filter cases ported from Lite's
  `store::tests::sql_and_live_filter_semantics_agree` (case-insensitive `q` incl. app,
  `%`/`_` literals, app/method/status class/ip/source/unknown/host exactness, combined
  filters, blank + `all` sentinels ignored). Each case asserts the same predicate as
  `ListFilter::matches`.

Behavior covered besides the golden files:

- `RequestPage::from_newest_first` reproduces cursor pagination: newest-first `(ts, id)`
  keyset, strict `(ts,id) < cursor`, inclusive totals including rows newer than the
  cursor, live inserts causing no duplicate/shift, limit clamp 1..=1000, `next_cursor`
  only when a next row exists.
- `peer_is_online` requires alive + running + handshake within the inclusive 180_000 ms
  window; stale/dead snapshots downgrade live counters to `stale` and omit online;
  SingBox counters stay `null`/`unknown` (both direct and blocked-QUIC policies);
  WireGuard policy/counters mappings and timeline ordering are covered.
- `ListFilter`/`EventEnvelope` SSE filter rule: request envelopes obey the same filter,
  WS notifications always pass.
- Identity strings/enum spellings: persisted/API `identity_source`/`confidence` strings vs.
  snapshot `PeerIdentity` snake_case (`inferred_source_ip`/`transport_confirmed`) and the
  UI short form (`inferred`/`confirmed`), plus length-prefixed identity keys that cannot
  collide on `:` and are scoped by network/instance/generation.
- Schema/version boundary and `REQ_BODY_STATES`.

## 4. Dependency graph / boundary evidence

- Normal tree of `proxybot-core` (`core-cargo-tree.txt`): only
  `serde` → `serde_core`, `serde_derive` → `proc-macro2`, `quote`, `syn`, `unicode-ident`.
  `serde_json` and its `itoa`/`memchr`/`zmij` helpers are dev-only and absent from the
  normal tree.
- `crates/proxybot-core/scripts/check-boundary.sh` → `BOUNDARY CHECK OK`
  (`core-boundary.txt`): enforces the normal tree's allow-list, rejects
  `rune/axum/tokio/rusqlite/sqlx/sqlite/tauri/hyper/winit/wgpu/gtk/webkit/iced/egui/eframe/slint`,
  rejects direct `std::fs`/process/env/socket use in `src/`, and (as of MIN-46) requires
  `proxybot-core` to be a dev-dependency only in `minimal/Cargo.toml` while the
  normal/release edge of `minimal` excludes proxybot-core and Rune. (At MIN-44 the
  manifest had no mention at all; MIN-46 added the test-only harness dependency.)
- `git diff 51204db..HEAD -- minimal` is empty; no file under `minimal/`, `.github/` or
  release workflows was edited. No Rune dependency was introduced.

## 5. Gate summary (new workspace)

| Check | Result | Evidence |
| --- | --- | --- |
| `cargo fmt --check` | exit 0 | `core-fmt.txt` |
| `cargo check --locked` | exit 0 | `core-check-locked.txt` |
| `cargo clippy --locked --all-targets -- -D warnings` | exit 0 | `core-clippy.txt` |
| `cargo test --locked` | 2 + 17 passed, 0 failed | `core-test.txt` |
| `cargo tree --locked -e normal` | 12-line tree, serde only | `core-cargo-tree.txt` |
| boundary script | `BOUNDARY CHECK OK` | `core-boundary.txt` |
| Lite baseline tests | 150 passed / 6 ignored (full access; see §1) | `baseline-test*.txt` |
| Lite clippy | exit 0 | `baseline-clippy.txt` |
| Lite fmt | **pre-existing exit 1** (not changed) | `baseline-fmt.txt` |

Exit codes are in `docs/status/evidence/min44/core-gates.txt` and `baseline-meta.txt`.

## 6. Residual risks / explicit non-goals before D1b

1. **No producer is wired to core yet.** `minimal/` still owns its duplicate types/SQL and
   does not depend on `proxybot-core`. The contract is enforced only by golden tests and
   source parity copied from Lite; drift is possible until D1b migrates the adapters and
   deletes the duplicates. D1b must add compile-time use, not keep two copies.
2. **SQL twin is not shared.** `ListFilter::matches` is pure and golden-tested against the
   Lite fixture rows, while Lite's `where_clause()` remains the SQL authority. D1b should
   either generate the WHERE predicate from a shared core filter or keep Lite's existing
   `sql_and_live_filter_semantics_agree` gate while wiring the adapter.
3. **Rustfmt on `minimal/` was already red** (106 hunks/10 files). D1a deliberately did
   not reformat the Lite tree; this is a pre-existing repository condition, not a D1a
   regression. Any future formatting pass needs its own scoped change.
4. **Local sandbox note.** One baseline test needs `/bin/ps`; it passed in a full-access
   rerun. CI is unaffected (it runs normally), but sandboxed local runs can report that
   single false failure.
5. **Golden smoke values are environment-specific** (`data_dir=/tmp/pb2-d1-smoke`,
   ports 18088..18090, `lan_ip=198.18.0.1`, timestamp). They verify JSON shape and
   descriptor values; they are not a production-data assertion.
6. **No engine extraction in this issue.** No listener, CA generation, SQLite, rules
   filesystem, Hudsucker, Gateway/WireGuard runtime, daemon, multi-frontend attach or
   cancellation semantics were moved (all remain D1b). Gateway constructors here are pure
   projections for DTO parity; D1b must make the runtime authoritative.
7. **No new CI job / package boundary enforcement in workflow yet.** `crates/Cargo.lock`
   is committed and the boundary script is runnable locally; wiring it into CI (and
   Windows cargo check for the pure crate) should be part of D1b/CI follow-up. No
   `.github/` change was made to avoid touching the Lite release/workflow line in D1a.
   Windows compilation of `proxybot-core` is not claimed here (no target toolchain on
   this host); it uses only `std` + `serde`, but CI verification is still open.
8. **Schema versioning remains implicit.** Lite has no `PRAGMA user_version` (0); core
   records the four-table baseline and `CORE_SCHEMA_VERSION=1` but owns no migration.
   PB2-D2's schema/version negotiation should not treat `user_version=0` as a real
   revision; D1b must establish the migration/version strategy without changing existing
   DB compatibility.
9. **String-typed legacy fields remain tolerant.** `DeviceRecord.identity_source` /
   `confidence` stay `String` (Lite/DB compatibility); typed helpers return `None` for
   unknown/new values. D1b must not reject such legacy rows when adding enums to the
   engine.
10. **No push / tag / Release / Linear changes** were made. `main` and the D0 worktree were
    not modified by this worktree.

## 7. Command reference

```sh
# baseline (main-equivalent minimal/, before adding crates/)
cargo test --locked --manifest-path minimal/Cargo.toml
cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets --no-deps -- -D warnings
cargo tree --locked --manifest-path minimal/Cargo.toml

# new core workspace
cargo fmt --manifest-path crates/Cargo.toml --check
cargo check --locked --manifest-path crates/Cargo.toml
cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path crates/Cargo.toml
cargo tree --locked --manifest-path crates/Cargo.toml -e normal
sh crates/proxybot-core/scripts/check-boundary.sh
```
