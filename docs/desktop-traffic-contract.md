# PB2-D4 / MIN-37 — Rune Traffic contract, detail/export boundary and limits

This document defines the D4 Traffic slice in the Rune desktop shell on top of
the D3 real `proxybot-engine` backend (`desktop/src/engine_backend.rs`) and
typed Tokio bridge (`desktop/src/bridge.rs`). D4 does **not** modify
`crates/proxybot-core`, `crates/proxybot-engine`, `minimal/`, or D5 files; it
creates no second database, no second store, no JS runtime and no parallel
capture path. All traffic reads go through the existing D3 backend worker and
reuse `Query::ListRequests` / `RequestDetail` / `WsHosts` / `WsFrames` /
`TlsHosts` / `ListFilter` / `PageCursor` / `Command::ClearCaptures`.

## 1. Typed bridge protocol (D4-A)

New typed `BridgeCommand` variants (bounded command queue capacity 16, UI
`try_send`, typed `BridgeSubmitError` for closing/closed/not-connected/full):

- `TrafficQuery(TrafficQueryRequest { request_id, generation, kind, filter, limit, cursor })`
  -> worker calls `BridgeBackend::traffic_query` -> `Query::ListRequests`
  (keyset `(ts DESC, id DESC)`, limit clamped 1..=1000, `PageCursor` string
  parsing with typed invalid-cursor error) -> `BridgeEvent::TrafficQuery(Box<TrafficQueryResponse>)`.
- `TrafficDetail(TrafficDetailRequest { request_id, generation, id })`
  -> worker calls `BridgeBackend::traffic_detail` -> `Query::RequestDetail`,
  `Query::TlsHosts`, `Query::WsHosts`, `Query::WsFrames { host, limit: 100 }`
  -> `BridgeEvent::TrafficDetail(Box<TrafficDetailResponse>)`.
- `TrafficExport(TrafficExportRequest { request_id, generation, filter, limit })`
  -> worker calls `BridgeBackend::traffic_export` -> real Engine
  `write_har(&core_filter, limit, &mut BoundedVecWriter(2 MiB))` + Lite
  `HarMetadata` summary -> `BridgeEvent::TrafficExport(Box<TrafficExportResponse>)`.

Engine worker events (`EventEnvelope::Request`/`Ws`/broadcast lag) travel over
the existing bounded 64-channel event forwarder into
`BridgeBackendEvent::Traffic { row: Box<TrafficRow> }` / `Ws` / `Lagged` and
become coalescible `BridgeEvent::TrafficLive(TrafficLiveBatch { rows (max 256),
lagged, overflow })` + existing coalescible `Metrics`. No UI-thread DB/TLS/
socket/large-file work is added; detail and HAR payloads are bounded owned DTOs
delivered through the typed bridge event queue (capacity 8, drain 4/frame) with
the existing backpressure counters and explicit shutdown/join ordering.
`EngineBridge::submit` rejects any traffic command while closing/closed/not
connected. `TrafficQueryKind` is `Initial`, `Filter`, `ManualRefresh`, `Older`.

## 2. Ordering, deduplication and gap rules (D4-A/B)

1. **Server order:** Engine pages are newest-first by `(ts DESC, id DESC)` using
   `PageCursor` keyset pagination. The UI keeps `TrafficUiState.rows` sorted by
   the same comparator (`ts_ms` desc, `id` desc); every merge checks order in
   tests.
2. **Dedupe:** All paths (initial page, older page, manual refresh, live event)
   merge by request `id`. Existing ids update metadata in place (preserving a
   cached detail error when the incoming summary has none) and are counted as
   `live_duplicates` for live events; a duplicate never creates a second row.
3. **Generation/reset:** Every filter apply/reset increments
   `TrafficUiState.generation`, clears rows/selection/detail cache/export and
   starts a new bounded query. Query/detail/export responses whose generation or
   request id is stale are ignored and counted in `stale_responses` (typed
   `TrafficQueryKind`/request id correlation protects pagination + filter
   switching).
4. **Historical pagination:** `Load older` uses the page `next_cursor`. With
   the path post-filter extension (`needs_post_filter`), the worker scans up to
   `MAX_TRAFFIC_SCAN_ROWS = 4096` engine rows per request and, when stopping
   mid-page, emits a cursor from the last kept row so no row is skipped or
   repeated; `scan_limited` is surfaced. Loaded rows are bounded by
   `BridgeConfig.traffic_rows` (default 10,000; benchmark/test sets 1,000);
   insertion beyond the cap drops the oldest loaded row and marks
   overflow/gap instead of growing memory.
5. **Live stream:** Real `RequestSummary` events are mapped to `TrafficRow` in
   the engine event thread and delivered as coalescible `TrafficLive` batches.
   The current filter is applied with the shared core predicate; non-matching
   rows increment `live_filtered` and are not inserted. Live events arrive
   without a manual refresh; `live_received/live_inserted/live_filtered/
   live_duplicates/live_overflow` are exposed in `TrafficCountersSnapshot` and
   status JSON (counters only, never content).
6. **Pause is UI freeze only:** There is no engine pause API (`proxybot-engine`
   has no capture pause contract). The control is labelled **“暂停 UI 更新（冻结
   视图）” / “恢复 UI 更新”** and the banner/toast explicitly say **“捕获仍在继续”**;
   it never claims to stop capture. While frozen, live events increment
   `pending_live` and do not mutate rows. Resume clears pending, triggers a
   manual refresh, and backfills missed rows (deduped).
7. **Gap rule:** A gap is explicit, never silently ignored:
   - engine broadcast lag -> `TrafficLiveBatch::lagged(skipped)`;
   - live batch overflow (rows beyond 256 or loaded-row cap pruned) -> `overflow`;
   - bridge event queue drops (`dropped_full` increases) -> UI detects the
     counter difference and calls `TrafficUiState::note_dropped_full`.
   Any gap sets `stream_gap = true`, marks `total_exact = false`, increments
   `live_overflow`, and renders **“实时流缺口 N 条（手动刷新可补齐）”**.
   Manual refresh merges the newest page, clears the gap flag, and restores
   exactness where the server can; historical older pages remain deduped and
   cursor-keyed.
8. **Clear:** The dangerous confirmation triggers the existing typed
   `BridgeCommand::ClearTraffic` -> `Command::ClearCaptures` SQLite clear;
   completion resets rows/pagination/selection/detail/export and shows the
   `traffic-empty` state. Capture listeners/profile lease remain engine-owned
   and are untouched by UI traffic state.

### Filter semantics (D4-B)

| UI field | Core/Engine mapping | Semantics |
| --- | --- | --- |
| `q` (`traffic-filter-q`) | `ListFilter.q` | Lite/Engine full-text over `host`, `path`, `app` (case-insensitive substring) |
| `host` (`traffic-filter-host`) | `ListFilter.host` | Exact host match |
| `path` (`traffic-filter-path`) | D4 extension: engine `q=path` superset + bounded worker post-filter on path; if `q` also set, both are enforced | Path substring; **recorded core gap:** `ListFilter` has no path-only field |
| `app` (`traffic-filter-app`) | `ListFilter.app` | Exact app match |
| `method` (`traffic-filter-method`) | `ListFilter.method` | Case-insensitive input normalized to uppercase (Lite/Engine) |
| `status` (`traffic-filter-status`) | `ListFilter.status` | Status class `2`/`3`/`4`/`5` (also accepts `2xx` normalized to `2`) |
| `source` (`traffic-filter-source`) | `ListFilter.source_type` | Exact source type (`local_proxy`, `gateway`, ...) |

All fields combine with AND. The real-engine fixture parity test compares UI
pagination/filter results row-for-row with `proxybot_core::ListFilter::matches`
over the same fixture (including q/host/path/app/method/status/source and
combined filters) and checks no duplicates/omissions.

## 3. Traffic table and shell states (D4-B/C)

- Virtual list keyed `rows-scroll`/`row-{index}` renders `method`, `status`,
  `host`, `path`, `source`, `protocol`, `time`, `duration`, `app` and `error`
  from bounded summary rows; summary strings pass `redact_text` at display
  (`truncate_fade` keeps single-line layout bounded). **Recorded core gap:**
  `RequestSummary` has no `error` field; the row error column shows `—` until
  the explicit on-demand detail is loaded, then displays the redacted detail
  error for that row. The raw detail panel explicitly shows the raw error.
- Filter switch, manual refresh (`traffic-refresh-button` and toolbar
  `refresh-button` via snapshot refresh), pause/resume (`traffic-pause-toggle`),
  Load older (`traffic-load-older-button`), row selection, detail close and
  dangerous clear are all typed actions with loading/empty/error/ready markers:
  `traffic-loading`, `traffic-empty`, `traffic-error`, `traffic-ready`;
  duplicate/closing/disconnected actions return typed rejection/toast/status.
- Narrow window (`window_width < 760`): sidebar shrinks to 130pt; filter inputs
  stack in compact keyed 2-column rows with Apply/Reset visible; the draft
  self-test card is hidden; detail title/actions stack with `copy-curl`/`close`
  at the top; long labels truncate via `truncate_fade`; real headless gate
  captures and asserts keys/geometry at `640x520` with no layout-warning tree.

## 4. On-demand detail, bounded cache and sensitive cleanup (D4-C)

- Selecting a row submits `TrafficDetailRequest` for its id; no headers/body
  are loaded into the global snapshot/status. Detail request fetches
  `Query::RequestDetail` plus matching `TlsHosts`, `WsHosts`, and bounded
  `WsFrames` (100 frames) and displays summary, duration, raw error, SNI/TLS
  attempts, WS frames, request/response headers, request/response bodies and
  `copy-curl`.
- Limits: `DETAIL_BODY_MAX_BYTES = 16 KiB` per body preview (UTF-8-boundary
  truncation with explicit marker + `ui_truncated`), headers capped at 128
  entries / 4 KiB per value, WS payloads at 8 KiB, WS frames at 100, TLS
  matches at 16; `BodyPreview.ui_truncated`/`truncated` and
  `TrafficDetailView.truncated_by_ui` mark incomplete captures.
- Cache: `TrafficDetailCache` is bounded to `DETAIL_CACHE_MAX_ENTRIES = 4` and
  `DETAIL_CACHE_MAX_BYTES = 512 KiB`, evicting by entry/byte cap; only the
  current selection is rendered. Sensitive detail/export/cache is cleared on
  selection switch, close, filter apply/reset, leaving Traffic route,
  disconnect/closing/closed, quit/force cleanup, `AppState::Drop`, and bridge
  shutdown. Unit tests assert cache bounds and clear; UI tests assert closed
  tree/status/diagnostics contain no header/body/WS/error/path secrets.
- Sensitive headers/body/raw error/path are only in the explicit detail panel
  (or explicit export panel/copy) — never in diagnostic events, copied
  diagnostics summary, toasts, `last_event`, status JSON, or rendered summary
  rows. Status exposes counters only: `traffic_loaded_rows`, `traffic_total`,
  `traffic_loading`, `traffic_paused`, `traffic_stream_gap`,
  `traffic_filter_active` (no filter values), live/cache counters,
  `traffic_export_active/bytes` (no content).

## 5. Explicit export (D4-D)

- **HAR** (`traffic-export-har-button`, explicit click only): backend reuses
  real Engine/Lite `write_har` with the current core `ListFilter` and optional
  limit, collecting JSON through `BoundedVecWriter` capped at
  `HAR_EXPORT_MAX_BYTES = 2 MiB` (fail-closed typed error; no partial/unbounded
  memory). `HarMetadata` summary (scope/total/exported/row_limit/retention/
  body truncation) and a bounded 512-byte preview appear only in the explicit
  `traffic-export-panel`; `traffic-copy-har-button` copies only on explicit
  click. Export content/flags are cleared on filter switch/selection/exit and
  never enter status/diagnostics/logs. A path post-filter cannot be represented
  in Engine/Lite `ListFilter`; export returns a typed rejection explaining the
  gap instead of exporting a mismatched scope.
- **cURL** (`copy-curl-button`, explicit selected detail only): pure Rust port
  of Lite `minimal/web/curl.js` safety rules — `sh`/`zsh` only, every argv
  entry POSIX single-quote escaped (`'` -> `'\''`), rejects NUL/ambiguous Host
  headers/port/destination mismatch, drops `content-length`, rejects
  `x-proxybot-decoded-from`, rejects `@`-leading header lines, requires
  `req_body_state` `complete` (with non-truncated UTF-8 body) or `none`, rejects
  truncated/unknown/unavailable/UI-truncated request bodies, uses `--globoff`
  / `--url` / `--header` / `--data-raw`. Only the clipboard copy request is
  emitted on explicit click; nothing is written to status/logs.

## 6. Bounds summary

| Constant | Value |
| --- | ---: |
| `DEFAULT_TRAFFIC_PAGE_LIMIT` | 200 |
| `MAX_TRAFFIC_ENGINE_PAGE` | 1,000 |
| `MAX_TRAFFIC_SCAN_ROWS` (path post-filter) | 4,096 |
| `MAX_TRAFFIC_LIVE_BATCH_ROWS` | 256 |
| `DEFAULT_TRAFFIC_ROWS` (loaded-row cap default) | 10,000 |
| `DETAIL_CACHE_MAX_ENTRIES` / `BYTES` | 4 / 512 KiB |
| `DETAIL_BODY_MAX_BYTES` | 16 KiB |
| `DETAIL_HEADER_MAX_ENTRIES` / value | 128 / 4 KiB |
| `DETAIL_WS_FRAME_LIMIT` / payload | 100 / 8 KiB |
| `HAR_EXPORT_MAX_BYTES` / preview | 2 MiB / 512 B |

## 7. Recorded gaps (core/engine coordination — not edited in this issue)

1. `proxybot_core::ListFilter` has no path-only field. D4 implements `path` as
   an engine `q=path` superset + bounded post-filter; HAR export rejects path
   post-filter as not representable by Lite's `ListFilter`.
2. `proxybot_core::RequestSummary` has no `error` field; Traffic list rows show
   the error column from explicit detail cache only (redacted), while the raw
   error is in the explicit detail view.
3. `proxybot-engine` has no capture-pause API; D4 only freezes UI updates and
   labels it explicitly, never claims capture stopped.
4. D2 `profile.json` discovery is not published by desktop (no HTTP UI listener
   in D3/D4); OS profile lease bounds still apply.
5. No Windows real-window, physical OS IME/Cmd/VoiceOver/accessibility,
   signing/notarization or full bundle validation is claimed; these remain
   blocked/unverified inherited from ADR-0019.
