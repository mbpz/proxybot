# MIN-69 — Desktop typed read-only Gateway compatibility doctor and same-source Gateway cards

- **Issue / parent:** MIN-69 (parent MIN-63; ADR-0021 from MIN-64; Desktop CA
  service from MIN-65; Desktop Wi-Fi-only UI split from MIN-66; Lite alignment
  from MIN-67).
- **Branch / worktree:** `claude/min69-desktop-doctor` at
  `.agents/worktrees/claude-min69-desktop-doctor`
- **Base:** local `main@8f1504e` (merge of MIN-66; includes MIN-64/65/66/67
  locally). No main/push/Linear/tag/Release change.
- **Status:** implemented; Desktop targeted tests, clippy, fmt and real arm64
  UI gates pass; evidence/manifest written. **Not modified:** `minimal/**`
  (Lite), `crates/**` engine/core code, release/CI/package workflows, Desktop
  gateway start/stop control behavior.
- **Environment note:** Linear issue/comments were not fetched from this shell
  (no Linear tool/export); implementation follows the assigned MIN-69 brief,
  ADR-0021, and the MIN-64/65/66/67 reports on local main.
- **Delivery commit:** the commit that adds this file (SHA reported to the
  supervisor).

## 1. Implemented

### 1.1 Pure typed doctor DTO/model (`desktop/src/doctor.rs`)

- `GatewayDoctorReport` / `GatewayDoctorCheck` / `GatewayDoctorStatus`
  mirror the engine doctor contract: `schema_version`, platform, default and
  effective `TransportId`, selection source, block-quic flag, overall
  `INFO/OK/WARN/UNKNOWN/BLOCKED`, and per-check `id/title/status/detail/hint`.
- `GatewayDoctorReport::summary()` and `render_lines()` expose the same-source
  overall/counts/effective transport and each check line; `is_ready()` is true
  only when `overall == OK` and no check is blocked/warning/unknown.
- `availability_text()` and `overall_text()` are pure UI contract helpers:
  blocked/warning/unknown/Info/query-failure/missing reports are always shown
  as not-ready/UNKNOWN and point to the HTTP-proxy fallback; only an actual
  `overall=OK` report with no problem checks may show OK. Non-ready text never
  emits ASCII `ready`/`OK`.
- Unit tests cover status labels, blocked/warning/unknown/Info never ready/OK,
  ready/Info-check behavior, per-check rendering, and honest failure/missing
  states.

### 1.2 Read-only Desktop backend query (`desktop/src/engine_backend.rs`)

- New `BridgeBackend::d5_gateway_doctor(TransportId)` implementation in the
  real `EngineBackend` calls
  `proxybot_engine::gateway::doctor::compatibility_doctor` (macOS) with:
  - explicit selected transport (`SingBox` / `WireGuard`),
  - profile-scoped `<data-dir>/wireguard/peers.json` state path (profile
    isolation preserved),
  - optional explicit `PROXYBOT_SINGBOX_PROGRAM` path (stat/existence only;
    engine never executes it),
  - `tun=utun6`, `block_quic=false`.
- Engine report statuses map 1:1 to `GatewayDoctorStatus`; every string field
  is passed through `redact_text` before crossing to bridge/UI. No start/stop,
  no privilege escalation, no arbitrary user path execution, no key/token
  output. Non-macOS returns an explicit backend error.
- Tests verify profile state path isolation, explicit sing-box path plumbing,
  status/label mapping, and redaction of secrets in detail/hint.

### 1.3 Typed bridge and app wiring

- `desktop/src/d5_bridge.rs`: `D5GatewayDoctorResponse { transport, report,
  error }` and `D5BridgeEvent::GatewayDoctor`.
- `desktop/src/bridge.rs`: `BridgeCommand::D5GatewayDoctor(TransportId)`,
  `BridgeBackend::d5_gateway_doctor` (default error + Box forwarding + real and
  mock/test implementations), dedicated `BackendRequestKind`, worker dispatch,
  D5 reply variant, and bridge-task event mapping with redacted errors.
- `desktop/src/app.rs`: route entry to Gateway requests status plus both
  doctors; `request_d5_gateway_doctor` / `request_d5_gateway_refresh`; refresh
  button requests both; after control outcomes requests status + both doctors;
  doctor events apply per transport, failures clear the stale report for that
  transport, record redacted diagnostics/toasts and leave honest failure state.

### 1.4 Gateway cards (`desktop/src/components.rs`)

- All doctor rendering goes through the same `GatewayPage` doctor state:
  - **Ordinary Wi-Fi-only SingBox card** (`gateway-wifi-card`) shows
    `gateway-wifi-doctor-overall`, a compact scrollable
    `gateway-wifi-doctor-check-box` with `gateway-wifi-doctor-check-{id}` rows
    (`[STATUS] title (id) — detail · hint`), availability derived from the
    doctor (`gateway-wifi-availability`), and explicit HTTP-proxy fallback
    (`gateway-wifi-fallback`).
  - **Advanced/developer WireGuard card**
    (`gateway-wireguard-advanced-card`) shows
    `gateway-wireguard-doctor-overall`,
    `gateway-wireguard-doctor-check-box` / per-check rows, and fallback
    (`gateway-wireguard-doctor-fallback`).
  - Blocked/warning/unknown/failure never show ready/OK; controls remain
    visible above the scrollable check list; text states doctor is read-only
    and does not start/stop, elevate, or print secrets.
- Existing Wi-Fi-only/advanced copy, prerequisites, start/stop confirmation
  controls, device registry and guide are unchanged except the doctor/fallback
  presentation.

### 1.5 Tests, gate scripts and docs

- Targeted tests added across `doctor.rs`, `engine_backend.rs`,
  `d5_models.rs`, `d5_runtime_tests.rs`, `tests.rs` (including deterministic
  headless UI status/failure rendering and bridge round-trip with redacted
  secret failure), and `desktop/tests/d5_model_harness.rs` includes the new
  pure doctor module.
- New real arm64 gate `desktop/scripts/min69-doctor-gate.sh` runs the release
  binary on a temporary profile at 920x720 and 640x900, asserts doctor keys,
  overall/check text, honest blocked statuses, no `overall=OK`, and stores
  screenshots/trees/observed values (temp profile path sanitized).
- Updated `desktop/scripts/min66-ca-qr-gate.sh` for the new doctor keys/text in
  the Gateway split screenshot.
- Updated `desktop/README.md` (new MIN-69 section), root `README.md` and
  `README.zh-CN.md` Desktop Preview description.

## 2. Verification actually run

| Check | Result |
| --- | --- |
| `cargo test --locked --manifest-path desktop/Cargo.toml` | **PASS**: 74 passed + `d5_model_harness` 8 passed, 0 failed |
| `cargo clippy --locked --manifest-path desktop/Cargo.toml --all-targets -- -D warnings` | **PASS** |
| `cargo fmt --manifest-path desktop/Cargo.toml -- --check` | **PASS** |
| Real arm64 release build | **PASS**: `cargo build --release --locked --manifest-path desktop/Cargo.toml` (2m53s) |
| Real arm64 MIN-69 doctor gate | **PASS** at 920x720 and 640x900; screenshots/trees captured; observed SingBox `overall=BLOCKED · effective=singbox · 3 blocked · 0 warning · 3 unknown · 14 checks`; WireGuard `overall=BLOCKED · effective=wireguard · 1 blocked · 1 warning · 0 unknown · 10 checks`; availability `可用性：未就绪`; no `overall=OK`; fallback HTTP proxy shown |
| Real arm64 MIN-66 CA/QR regression gate | **PASS** (updated doctor expectations) |
| Real arm64 MIN-54 guide regression gate | **PASS** |
| Real arm64 headless regression gate | **PASS** |
| Evidence manifest | `MANIFEST.sha256` verified (see below) |

### Evidence (`docs/status/evidence/min69/`)

- `gateway-doctor-regular.png` / `gateway-doctor-regular-tree.json` (920x720):
  ordinary SingBox card with doctor overall + scrollable per-check rows,
  availability/fallback, advanced WireGuard card with its doctor.
- `gateway-doctor-narrow.png` / `gateway-doctor-narrow-tree.json` (640x900):
  same doctor states in narrow viewport.
- `observed-ui-values.json`: extracted real overall/per-check/fallback strings
  (temp profile path sanitized to `<profile>`).
- `min69-gate.txt`, `min66-regression-gate.txt`,
  `min54-regression-gate.txt`, `headless-regression-gate.txt`.
- `desktop-test.txt`, `desktop-clippy.txt`, `desktop-fmt.txt`,
  `environment.txt`, `scope-and-limits.txt`, `MANIFEST.sha256`.

## 3. Uncovered / explicit limits

1. **Physical acceptance:** no physical Android/iOS device or MIN-68 matrix was
   run; no real root/TUN/pf gateway start, external sing-box execution or
   physical WireGuard VPN validation was performed. Real gate ran as non-root
   on a temp profile, so both real reports were honestly `BLOCKED`; successful
   `OK`/ready and failure/redaction paths are covered by deterministic/model,
   bridge and headless UI tests, not by a privileged real-backend success run.
2. **Platforms:** macOS arm64 real gate only. Non-macOS `d5_gateway_doctor`
   returns an explicit error (cfg path) but was not cross-compiled in this
   worktree.
3. **Scope:** `minimal/**` Lite files, `crates/**` engine/core implementations,
   Desktop release/package/signing workflows, main/push/Linear/tag/Release were
   not changed. The engine doctor remains the single source of checks/labels;
   Desktop only maps/redacts and renders it.
4. **UI evidence type:** screenshots/trees come from the real release binary's
   Rune headless snapshot path against the real `EngineBackend` and temp
   profile (not a human driving a visible window); no real browser/phone
   interaction is claimed.
5. **Linear:** issue description/comments were not fetched in this shell; the
   implementation follows the supervisor brief and ADR-0021/previous reports.
