# MIN-46 (PB2-D1a-R) — `proxybot-core` drift audit and Lite differential verification

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-d1a-hardening` at `.agents/worktrees/dsh-pb2-d1-core`
- **Base:** `main@48950cc` (the MIN-44 commit merged to main). No main/push/Linear/tag/Release changes.
- **Scope:** audit every public `proxybot-core` type/constructor/error/default/limit against
  the authoritative `minimal/` implementation, add an executable differential harness, fix
  confirmed drift, update boundary/README/evidence.
- **Explicit non-goals:**
  - no `proxybot-engine`, no runtime extraction/wiring, no production `minimal/` behavior,
    DB/schema/API change (all `minimal/` additions are `#[cfg(test)]` + a test-only
    dev-dependency), no Rune/desktop change, no engine work (MIN-45 is separate).

## 1. Result

- **2 confirmed error-contract drifts fixed**, plus **2 completeness gaps closed**
  (`RulesDocument::classify`, `TLS_HOSTS_LIMIT`) and **1 unreachable error class fixed**
  (`CoreErrorKind::Internal` had no variant producing it).
- **16 new differential tests** executed inside the real Lite test binary (same input ->
  Lite authority and core, compare). New total: **166 passed, 0 failed, 6 ignored** (was
  150 passed, 6 ignored at main).
- **`proxybot-core` tests: 20 passed** (2 unit + 18 integration; previously 19).
- No field/order drift was found in the tested Request/Device/Gateway/Setup DTOs; no drift
  in ListFilter SQL-vs-live-vs-core on 19 filter cases, cursor/limit semantics, identity
  keys/validation, Gateway freshness/counters, WS/TLS limits, rule classification, or schema
  columns after the fixes.
- `minimal` **production/release edge remains unchanged**: `proxybot-core` is a
  dev-dependency only; `cargo tree --locked --manifest-path minimal/Cargo.toml --edges normal`
  excludes `proxybot-core` and Rune. No production `minimal/` source line was changed.

## 2. Confirmed drift and fixes

### 2.1 `CoreError::RequestNotFound` wire text (confirmed drift)

- **Lite authority:** `minimal/src/web.rs::detail` returns
  `(StatusCode::NOT_FOUND, "request not found")` for a missing request id.
- **Before:** `CoreError::RequestNotFound { id }` displayed `request not found: {id}`.
  Adapters using core's `Display` would have emitted a body that Lite never emits.
- **Fix:** `Display` is now exactly `request not found`; the `id` field remains for context.
  `CoreErrorKind` stays `NotFound`.
- **Regression:** `web::core_parity_tests::error_wire_wording_matches_core_error_contract`
  calls the real async `detail` handler and compares its `String` to core `Display`.
  Core unit test updated.

### 2.2 `CoreError::InvalidRules` missing `invalid rules: ` prefix (confirmed drift)

- **Lite authority:** `minimal/src/web.rs::put_rules` returns
  `400` with `format!("invalid rules: {error}")` when `Rules::parse` fails.
- **Before:** `CoreError::InvalidRules { message }` displayed only `message`.
- **Fix:** `Display` now formats `invalid rules: {message}` and documents that `message` is
  the underlying detail.
- **Regression:** the same web parity test calls `put_rules` with invalid YAML, requires the
  response prefix and compares the complete wire text with
  `CoreError::InvalidRules { message: <detail> }.to_string()`.

### 2.3 `CoreErrorKind::Internal` was unreachable (confirmed weakness)

- **Before:** `CoreErrorKind::Internal` existed but no `CoreError` variant mapped to it.
- **Fix:** added `CoreError::Internal { message }` mapping to `CoreErrorKind::Internal`
  (`Display` is the adapter's original message, matching `web.rs::internal_error` which
  returns `error.to_string()` at HTTP 500). Core unit test added.
- **Note:** no core operation returns `Internal`; it exists for adapter errors above this
  layer, so it is not part of the differential handler matrix except the enum/kind test.

### 2.4 Completeness gaps closed (not value drift)

- **`RulesDocument::classify` was missing.** D1a only had `AppRule`/`RulesDocument` DTOs, so
  the pure longest-domain-suffix classification (used by capture via `rules::Rules::classify`)
  had no core counterpart. Added the exact same algorithm:
  lowercase host after stripping trailing dots; lowercase domain without a leading `*.`;
  `host == domain || host.ends_with(".{domain}")`; longest domain wins; ties keep the first
  rule; source `"rule"`. Parity test runs all embedded default-rule domains/subdomains and
  an explicit fixture (`suffix` ordering, case, trailing dot, empty host).
- **`TLS_HOSTS_LIMIT` was missing.** Lite `Store::tls_hosts` has `LIMIT 500`; added
  `observability::TLS_HOSTS_LIMIT = 500` and exported it. Parity inserts
  `TLS_HOSTS_LIMIT + 1` hosts into the real store and requires the returned length equals
  core's constant (and the newest host/ts ordering).
- **Boundary script assumption.** The D1a script rejected any mention of `proxybot-core`
  in `minimal/Cargo.toml`/lock. MIN-46 intentionally adds a **dev-only** dependency, so the
  script now requires: `proxybot-core` in `minimal`'s `[dev-dependencies]` only; absent from
  `[dependencies]`/`[build-dependencies]`; no Rune dependency (normal or dev); and the
  `minimal` normal/release edge (`cargo tree --edges normal`) excludes both `proxybot-core`
  and Rune. No release/CI workflow was changed.

## 3. Differential matrix (new tests)

All tests are **inside the real `minimal` test binary** (see files below); the core side is
the path dev-dependency under `crates/proxybot-core`. `json_parity` serializes the Lite
value, deserializes into the core type, reserializes and requires **byte-identical JSON**
(field names, field order, null/skip behavior), not just a loose Value compare.

| Requirement | Lite authority (same input) | Core counterpart | Test |
| --- | --- | --- | --- |
| Setup DTO fields/order | `web::SetupInfo` (real struct) | `SetupInfo` | `core_parity_tests::setup_info_field_set_and_order_match_lite` |
| ListFilter SQL vs live vs pure | real `Store::list_page` SQL over inserted rows + Lite `ListFilter::matches` | `ListFilter::matches`, `is_empty`, `RequestPage::from_newest_first` | `list_filter_sql_live_and_core_predicates_agree_on_all_fixture_cases` — 4 rows × 19 filter cases from the golden fixture; ids/total/cursor must match |
| Cursor pagination / limits | real SQLite `Store::list_page` with `limit` 0,1,10,25,1000,`usize::MAX`; 25 old rows then 5 newer live rows | `RequestPage::from_newest_first`, `PageCursor` | `cursor_pagination_limit_and_json_order_match_lite_sql` — page-by-page ids, totals, next cursor, no duplicates/shift |
| Request JSON order | `RequestSummary`, `RequestDetail` from real `Store::insert/detail` | core equivalents | same test + `request_detail_including_body_and_headers_matches_lite_json` |
| Request-page defaults/max/cursor text | real async `list` handler (1005 inserted rows; default limit, `MAX+1`, 0, blank/invalid cursor) | `DEFAULT_REQUEST_PAGE_LIMIT`, `MAX_REQUEST_PAGE_LIMIT`, `CoreError::InvalidCursor` | `web::core_parity_tests::request_list_default_clamped_limits_and_cursor_contract_match_core` |
| Device identity: confirmed/inferred/unknown/revoked | real `HandoffSigner` + `DeviceRegistry::observe_verified` / `revoke_device`; raw SQLite `identity_key` query | `DeviceRecord`, `IdentitySource`, `Confidence`, `wireguard_identity_key`, `tun_identity_key`, `DeviceResolution` | `device_identity_keys_records_and_validations_match_lite` — WG by public key, tunnel-address change, same IP/new generation, new key, unknown no-row, revoked resolution, exact `DeviceRecord` JSON order |
| Display-name/notes validation errors | public `rename_device` error `to_string()` (validation before lookup) | `normalize_display_name`, `validate_notes` | same test (empty/whitespace, newline, >64; >1024 notes, NUL) |
| Gateway policies/counters truth | `gateway_transport::TrafficObservability::wireguard(&WireGuardRuntimeStatus)` for all 9 health variants + `singbox(false/true)`, all capability/transport/enum variants, snapshots | `TrafficObservability::wireguard`/`singbox`, `TransportTrafficPolicy`, `GatewaySnapshot`, `PreflightReport` | `gateway_transport_policies_counters_and_snapshot_match_lite` — exact JSON for all classes, all policy/counter/status `as_str` values, counters_summary/policy_summary |
| Gateway freshness and UI view | real `gateway_ui::inner::wireguard_status_from_record` (alive × health × counter-status matrix) and `inner::from_snapshot` (singbox, alive × now) | `GatewayUiStatus::from_snapshot`, `normalize_snapshot_freshness`, `wireguard_health_for_view`, `peer_is_online` | `gateway_ui::core_parity_tests::wireguard_status_record_projection_and_freshness_match_core`, `singbox_snapshot_projection_matches_core`, `empty_and_unsupported_gateway_statuses_match_core` — raw JSON equality (timeline order included) |
| WS/TLS limits | real `ws_frames` async handler over 2005 stored frames; default 500, clamp 1..=2000, empty/absent host; real `Store::tls_hosts` over 501 hosts | `ws_frame_limit`, `DEFAULT_WS_FRAME_LIMIT`, `MIN/MAX_WS_FRAME_LIMIT`, `TLS_HOSTS_LIMIT` | `web::core_parity_tests::ws_frames_limit_and_empty_host_contract_match_core`, `sources_and_observability_dtos_and_limits_match_lite` |
| SourceGroups / WS / TLS JSON order | real `Store::sources`, `ws_hosts`, `ws_frames`, `tls_hosts` | `SourceGroups`, `WsHost`, `WsFrameRecord`, `TlsHost` | `sources_and_observability_dtos_and_limits_match_lite` |
| Rules classification / AppRule JSON | real `rules::Rules::parse(...).classify`; all default YAML domains and subdomains; `AppRule` | `RulesDocument::classify`, `AppRule` | `rules_classification_and_app_rule_json_match_lite` |
| Schema columns/version | real `Store::open`-created `history.sqlite`, `PRAGMA table_info`/`user_version` | `LITE_SCHEMA_TABLES`, `LITE_SQLITE_USER_VERSION`, `CORE_SCHEMA_VERSION` | `sqlite_schema_columns_and_user_version_match_core_baseline` |
| Error wire strings | real async `detail`, `har_summary(limit=0)`, `registry_device`, `registry_error`, `put_rules(invalid)`; real `clear` status, `ca_cert` headers, valid `put_rules` body | `CoreError` Display + kind, `CLEAR_CAPTURES_STATUS`, CA header constants, `RULES_UPDATED_BODY` | `web::core_parity_tests::error_wire_wording_matches_core_error_contract`, `clear_status_ca_headers_and_rules_response_match_core_constants` |

Coverage numbers: **9 tests** in `minimal/src/core_parity_tests.rs` (Setup, list filter,
cursor, detail, devices, gateway_transport, observability, rules, schema) + **3 tests** in
`minimal/src/gateway_ui.rs` + **4 tests** in `minimal/src/web.rs` = **16 new tests**.
Before MIN-46 the full minimal suite was 150 passed / 6 ignored; after is 166 passed / 0
failed / 6 ignored.

## 4. Source audit result (types, defaults, limits)

The test matrix is the executable part; this is the source audit disposition for the rest.
“Matched” below means both the runner and the code were compared against main@48950cc.

- **Matched via differential:** SetupInfo; RequestSummary/RequestDetail/RequestPage/
  SourceGroups; DeviceRecord + identity enums/strings; GatewaySnapshot / capabilities /
  policy / TrafficCounters / TrafficObservability / preflight / status; GatewayUiStatus
  (all view structs + timeline ordering); WsHost/WsFrameRecord/TlsHost; AppRule.
- **Matched via differential/defaults:** `RegistryError` class mapping (404/409/400),
  `DEFAULT_REQUEST_PAGE_LIMIT=200`, `MAX_REQUEST_PAGE_LIMIT=1000`,
  `WS default=500`, clamp `1..=2000`, `TLS_HOSTS_LIMIT=500`, `PEER_ONLINE_WINDOW_MS=180000`,
  `CLEAR_CAPTURES_STATUS=204`, `RULES_UPDATED_BODY`, CA headers, `CORE_SCHEMA_VERSION=1`,
  `LITE_SQLITE_USER_VERSION=0`, all four table column lists/order.
- **Matches by source audit (not separately executed or expensive):**
  - `MAX_ROWS=5000`, `MAX_BODY_BYTES=1 MiB`, `MAX_OBSERVABILITY_ROWS=20000`. These are
    retention/body constants copied verbatim from `store.rs`/`capture.rs`; exercising
    20,000 rows/retention cleanup would add a heavy test for a constant that is trivial
    to inspect. Treat as source-audited only.
  - `CoreError::Unsupported` (no Lite HTTP equivalent); `CoreError::InvalidLimit`
    wording is supplied by the adapter (`limit must be positive` verified through the
    real HAR handler).
  - `unsupported_gateway_status()` message is only produced on non-macOS
    (`gateway_ui::current_status` cfg branch); not executable on this macOS host, text
    copied verbatim from source.
  - `RulesDocument` YAML parse/to_yaml is intentionally not in core (no serde_yaml
    dependency); the adapter retains the existing serde_yaml parse/format behavior and
    only classification was pulled into core. `Rules::load_or_default` fallback semantics
    likewise remain engine/adaptor owned.
  - `MAX_OBSERVABILITY_ROWS` cleanup limits and DB retention SQL are not moved to core
    (schema-only baseline).
- **Defaults:** `TrafficPolicy { block_quic: false }`, `TrafficObservability::default`,
  `TransportTrafficPolicy::unknown`, `TrafficPathPolicy::unknown`,
  `GatewayUiStatus::default` etc. were serialized and compared; no mismatch found.
- **Identity string spellings:** persisted `identity_source`/`confidence` are short forms
  (`wireguard_peer`/`tun_source_ip`/`unknown`, `confirmed`/`inferred`/`unknown`) while
  snapshot `PeerIdentity` keeps `snake_case` long forms; both were compared through
  JSON string equality and enum `as_str` (no drift).

## 5. Files changed

Core (`crates/proxybot-core`):
- `src/error.rs` — RequestNotFound Display; InvalidRules prefix; Internal variant.
- `src/api.rs` — `RulesDocument::classify` (pure port).
- `src/observability.rs` + `src/lib.rs` — `TLS_HOSTS_LIMIT` constant/export.
- `tests/contract.rs` — new standalone rules/TLS limit assertions.
- `scripts/check-boundary.sh` — test-only dev-dependency + normal/release-edge check.
- `README.md` — MIN-46 parity harness notes.

Lite (`minimal/`, **tests only**):
- `Cargo.toml` + `Cargo.lock` — `proxybot-core` dev-dependency only (lock adds one
  `proxybot-core` package; normal/release tree unchanged).
- `src/core_parity_tests.rs` — new test module (9 integration tests).
- `src/gateway_ui.rs` — appended `#[cfg(all(test, target_os = "macos"))] mod core_parity_tests`
  (3 tests).
- `src/web.rs` — appended `#[cfg(test)] mod core_parity_tests` (4 tests).
- `src/main.rs` — `#[cfg(test)] mod core_parity_tests;` declaration only.
- No non-test production code path changed.

Docs/evidence:
- this report; updated `2026-12-27-min44-proxybot-core-baseline.md` note; core README;
  `docs/status/evidence/min46/` gate logs + manifest.

## 6. Gates (this worktree, final state)

| Check | Result |
| --- | --- |
| `cargo fmt --manifest-path crates/Cargo.toml --check` | exit 0 |
| `cargo check --locked --manifest-path crates/Cargo.toml` | exit 0 |
| `cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings` | exit 0 |
| `cargo test --locked --manifest-path crates/Cargo.toml` | **2 unit + 18 integration passed, 0 failed** |
| `cargo test --locked --manifest-path minimal/Cargo.toml` | **166 passed, 0 failed, 6 ignored** |
| `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets --no-deps -- -D warnings` | exit 0 |
| `rustfmt --edition 2021 --check` on the three new/changed test-containing files (`core_parity_tests.rs`, `gateway_ui.rs`, `web.rs`) | exit 0 |
| `cargo fmt --manifest-path minimal/Cargo.toml --check` | **exit 1 — same pre-existing baseline drift** (10 files: ca, capture, gateway_handoff, gateway, main, maintenance, sniff, store, tun_probe, wireguard_runtime; 105 hunks; untouched by this change; see MIN-44 baseline report) |
| `sh crates/proxybot-core/scripts/check-boundary.sh` | `BOUNDARY CHECK OK` |
| minimal normal/release edge | excludes `proxybot-core` and Rune (`cargo tree --edges normal`, 538 lines) |
| minimal tests before/after | 150 → 166 passed (16 new parity tests), 0 failed; 6 ignored both |
| main / D0 / engine worktree | not modified by this worktree |

Raw logs are in `docs/status/evidence/min46/` with `MANIFEST.sha256`.

## 7. Residual risks / still unverified

1. **Core still has no production consumer.** D1b must replace the duplicate Lite types/predicates
   with core/engine types. Until then the executable parity suite is the safety net; it is only
   run from `minimal` tests and is not wired into CI (no `.github/` change here — release/CI
   flow is out of scope).
2. **Cheap source-audited-only items** are listed in §4 (retention constants, body size constant,
   non-macOS unsupported gateway message, YAML parse/load fallback). No claim of runtime
   execution for them.
3. **Windows core compile** was not run (no Windows target in this environment); core is pure
   `std` + `serde` and `#![forbid(unsafe_code)]`.
4. **Test-only dependency:** `minimal/Cargo.lock` now records `proxybot-core` because of the
   dev-dependency. The normal/release edge excludes it; verify the packaged release binary
   remains byte-compatible during D1b. No production crate imports core.
5. **Gateway freshness semantics remain pure projections:** core copies the status projection
   logic; the runtime (`gateway_run`/`wireguard_daemon`/stores) remains authoritative in D1b.
   `TrafficObservability::wireguard` still requires the adapter to pass the full counters
   sample (our parity test feeds the converted real sample; no drift observed). Don't
   interpret core as owning sampling.
6. **Pre-existing minimal rustfmt drift** remains; formatting was not applied to baseline
   files to avoid unrelated production diffs.
7. **No engine/runtime code moved**; no daemon/multi-frontend attach/Rune changes.
