# MIN-29 (GW-R12) — SingBoxTransport Beta compatibility boundary, exclusivity, doctor and migration

- **Date:** 2026-12-27
- **Branch / worktree:** `dsh/pb2-gw-r12-singbox-compat` at
  `.agents/worktrees/dsh-pb2-gw-r12-singbox-compat`
- **Base:** `main@027ac5069364b0b36973184ffefdede3fc831981` (MIN-49 gateway
  runtime and MIN-52 runtime fixes are included on main).
- **Status:** W1–W6 implemented and verified locally; ready for supervisor
  review. No main change, push, Linear state change, tag or Release; the cmux
  MIN-39 worktree and its store/api/profile/run_start changes were not touched;
  desktop/Rune was not touched.
- **Delivery commit:** the commit that adds this file (SHA reported to the
  supervisor in the final delivery).

## 0. Result

| Work item | Result |
| --- | --- |
| W1 exclusivity | Engine-owned host-wide **transition gate + durable backend lease** (`gateway::lease`) using atomic non-blocking `flock`. Both backends acquire it before doing work; the sing-box supervisor and WireGuard runtime/daemon hold it for their lifetime. Concurrent starts grant exactly one owner; two backends never run in parallel. `LEGACY_DEFAULT_TRANSPORT` remains `TransportId::SingBox` and the CLI `--transport` default remains `"singbox"`. |
| W2 labels | Canonical `TransportMaturity` (`BetaCompatibility` / `ReleaseCandidateOptIn`) and `display_label()`/`maturity_summary()` in `proxybot-core`; engine/core rustdoc, CLI help/start/status output, Web UI, README and Gateway guide now say **SingBox (Beta compatibility)** and **WireGuard (Release Candidate, opt-in)**. No claim that the default Release is free of sing-box; the unchanged default is documented until MIN-26. |
| W3 doctor | New non-printing typed engine `gateway::doctor` (request/report/check/status, serde) plus Lite renderer and `proxybot gateway doctor` subcommand. Checks selection/maturity, lease occupancy, legacy state, root/TUN/pf, external sing-box availability (stat only, never executed), version hint (`UNKNOWN`), WireGuard RC prerequisites/policy toggle, local capture proxy, LaunchDaemon and migration/rollback hints. No secrets; unverifiable checks are `UNKNOWN`, never `OK`. |
| W4 migration | New `docs/gateway-compatibility-migration.md`: device/network selection matrix, SingBox retention cases, data ownership/preservation table, repeatable WireGuard→SingBox and SingBox→WireGuard steps, future MIN-26 rollback boundary, and keep/extract/deprecate evaluation (keep in-tree; no evidence to remove or extract). `docs/gateway-beta.md` and README updated. |
| W5 automation | New engine unit/integration tests and Lite tests listed below; existing root/state-recovery/fake-transport/runtime regressions still pass. |
| W6 delivery | Independent commit on the branch; evidence in `docs/status/evidence/min29/` with `MANIFEST.sha256`. Gates listed below. Does not include a MIN-26 default switch or a MIN-24 physical acceptance claim. |

## 1. W1 — Engine-owned backend exclusivity

New module `crates/proxybot-engine/src/gateway/lease.rs` (macOS Gateway stack):

- **Transition gate** `/tmp/proxybot-gateway-backend.transition`: held for the
  whole `gateway start` operation (preflight, spawn and readiness wait) by both
  `gateway_run::start` and `wireguard_daemon::start_detached`. Concurrent starts
  fail fast with `another gateway start is already in progress`.
- **Durable backend lease** `/tmp/proxybot-gateway-backend.lease`: acquired by
  the running owner for its entire lifetime:
  - `gateway_run::supervise` acquires `singbox-supervisor` immediately after the
    instance lock and before any pf/TUN/state side effects; held until the
    supervisor exits on every normal/error/cleanup path (RAII drop).
  - `WireGuardTransport::start` acquires `wireguard-transport` before starting
    the runtime; the `LeaseGuard` lives in the `ActiveWireGuardRuntime` and is
    dropped only after `stop` stops the runtime/port. The detached daemon child
    (`gateway wireguard-daemon`) starts the same transport, so it holds the
    lease before binding UDP.
- **Atomicity:** both locks are `flock(LOCK_EX | LOCK_NB)` on separate open file
  descriptions; at most one owner across threads and processes. `preflight`
  state-file checks (`singbox_active`, `wireguard_daemon::is_running`) remain
  advisory diagnostics only. The durable lease is authoritative: `start`
  acquires the lease, and a probe that cannot read the lock reports
  `Unavailable` and makes preflight not ready rather than pretending success.
- **Cross-user:** the root supervisor and unprivileged WireGuard daemon share
  the `/tmp` lease file (mode 0666, `O_NOFOLLOW`, `O_CLOEXEC`, regular-file
  check). The record contains only backend id, owner label, pid, optional
  instance id and acquire timestamp — no keys, tokens, peer state or traffic.
  A crashed holder releases `flock`; a stale record is ignored when the lock is
  free. The transition gate is independent of the durable lease so the CLI
  parent can hold the start gate while the child supervisor/daemon takes the
  durable lease.
- **Failure semantics:** `gateway_run::start` checks the durable lease (and the
  WireGuard daemon state) before spawning; `supervise` also acquires the lease
  before side effects. If a WireGuard owner wins the race, the start wait loop
  detects the conflicting WireGuard lease and breaks early, and the supervisor
  fails without touching pf/TUN state. `wireguard_daemon::start_detached`
  preflights, then the child daemon acquires the durable lease; a conflict
  fails before the daemon becomes ready.
- **Not flipped:** `transport::LEGACY_DEFAULT_TRANSPORT` is still
  `TransportId::SingBox`; `minimal` `gateway start --transport` still defaults
  to `"singbox"`. WireGuard requires explicit `--transport wireguard`. The
  migration doc states the MIN-26 boundary and no default-switch claim is made.

Wire change touches:
`crates/proxybot-engine/src/gateway/lease.rs` (new),
`gateway/mod.rs`, `gateway/transport.rs`, `gateway/run.rs`,
`gateway/wireguard_daemon.rs`.

## 2. W2 — Unified maturity labels/docs/capability/CLI/UI

- `crates/proxybot-core/src/gateway.rs`: added `TransportMaturity` and
  `TransportId::maturity()`, `display_label()`, `maturity_summary()`. Capability
  docs distinguish SingBox Beta compatibility (root/TUN/pf/launchd/external GPL
  sing-box, not bundled) from WireGuard RC opt-in (no root/TUN/pf/sing-box).
  `TransportCapabilities::singbox()`/`wireguard_contract()` docs updated; no
  policy behaviour changed.
- Engine rustdoc updated: `gateway/mod.rs`, `gateway/transport.rs`,
  `gateway/doctor.rs`, `gateway/lease.rs`.
- Lite CLI help (`minimal/src/main.rs` custom command reference and clap
  subcommand docs) now uses `SingBox (Beta compatibility)` and
  `WireGuard (Release Candidate, opt-in)`, states the default remains SingBox
  until the MIN-26 GA decision, states sing-box is not bundled, and documents
  `gateway doctor`.
- `minimal/src/gateway_run.rs` start/status output and
  `minimal/src/wireguard_daemon.rs` start/status output print the maturity
  labels; `gateway_doctor.rs` renders the engine report.
- Web UI (`minimal/web/index.html`, `minimal/web/gateway-ui.js`,
  `minimal/web/ui-regression.test.cjs`, `minimal/src/web.rs`) uses the same
  labels; WireGuard remains presented first with SingBox Beta compatibility
  nested below.
- Docs: `README.md`, `docs/gateway-beta.md`, new
  `docs/gateway-compatibility-migration.md`.

**main.rs isolation:** `minimal/src/main.rs` changes are limited to:
`mod gateway_doctor` declaration; `GatewayCommand::Start` doc + `--transport`
clap doc; `GatewayCommand::Doctor(gateway_doctor::DoctorArgs)` variant; its
dispatch arm; and custom command-list help lines. `run_start` was not modified
(no Beta/doctor wording added there). This is called out per the task's cmux
`run_start` coordination requirement.

## 3. W3 — Typed compatibility doctor / preflight

- Engine API: `proxybot_engine::gateway::doctor::compatibility_doctor(
  &CompatibilityDoctorRequest) -> CompatibilityDoctorReport`; typed
  `DoctorStatus` (`Info`, `Ok`, `Warning`, `Unknown`, `Blocked`),
  `DoctorSelectionSource`, `CompatibilityCheck` (id/title/status/detail/hint)
  and `CompatibilityDoctorReport` with `overall` and `fully_verified()`.
- Checks: `backend_selection` (legacy default vs explicit, maturity labels,
  MIN-26 boundary), `backend_lease` (free/held same/held other/unavailable),
  `legacy_backend_state` (sing-box state and WireGuard daemon state, advisory),
  `policy_toggle` (WireGuard rejects `--block-quic`, SingBox supports it),
  `local_capture_proxy`, `launchd_service`, `privileges` (SingBox root vs
  WireGuard no-root), `network_detection`, `tun_interface` (never creates TUN;
  absent => `UNKNOWN`), `pf_rules` (only inspects when already root; otherwise
  `UNKNOWN`), `external_singbox_binary` (stat/executable bit only),
  `singbox_version_compatibility` (`UNKNOWN`; doctor does not execute external
  binaries; v1.14.4-compatible/`-tags with_gvisor` hint),
  `wireguard_prerequisites` (existing secret-free `preflight_state`; no keys),
  `singbox_compat_optin`, `wireguard_rc_optin`, and
  `migration_and_rollback`.
- Safety: no printing in the engine; only fixed system probes (`/sbin/ifconfig`
  with `--tun`, `/sbin/pfctl -s info` only as root); a user-supplied
  `--singbox` path is never executed (test creates an executable fake script and
  asserts its marker file is absent); no durable lease acquired; no key material
  or handoff tokens read/printed (test asserts device/server private keys are
  absent from serialized report and rendered doctor output).
- `overall` is `Blocked` if any check is blocked; otherwise `Unknown` if any
  check is unknown; otherwise `Warning`; `Info` never masks a problem.
  `UNKNOWN` is never rendered as `OK` and makes `fully_verified=false`.
- Lite: `minimal/src/gateway_doctor.rs` parses `--transport`, `--singbox`,
  `--tun`, `--wg-state`, `--block-quic`, calls the engine and renders text;
  `proxybot gateway doctor` is added to the macOS gateway subcommands and help.
  Unknown transport values are rejected by the CLI parser.

## 4. W4 — Migration / downgrade / rollback matrix

`docs/gateway-compatibility-migration.md` contains:

- backend labels/prerequisites table and canonical labels;
- exclusivity model and lease file details;
- doctor scope and honesty rules;
- device/network selection matrix (WireGuard RC opt-in vs SingBox Beta
  compatibility retention cases vs HTTP proxy);
- data ownership/preservation table (WireGuard `peers.json`, daemon state,
  device registry rows, SQLite capture history, legacy
  `/tmp/proxybot-gateway/state.json` + instances, handoff key, lease files);
- repeatable steps: WireGuard→SingBox explicit rollback, SingBox→WireGuard RC
  opt-in, and future MIN-26 default-change rollback boundary;
- evaluation: keep SingBox in-tree now; extraction/deprecation requires the
  listed exit criteria and evidence; no compatibility capability was removed.

## 5. W5 — Automated coverage added

- `gateway::lease::tests`: durable lease exclusivity/RAII release, 8-thread
  concurrent grant exactly one owner, transition gate independence, probe
  free/held/unavailable (never fake free), sanitized world-accessible record.
- `gateway::transport::tests`: legacy default still SingBox + maturity labels;
  lease held by WireGuard blocks SingBox preflight; lease held by SingBox blocks
  WireGuard preflight/start; unavailable lease produces a typed failure.
- `gateway::run::tests`: transition gate rejects concurrent start; lease held by
  other backend rejects start before root work.
- `gateway::wireguard_daemon::tests`: detached start rejects active transition.
- `gateway::doctor::tests`: default SingBox Beta compatibility/MIN-26, explicit
  WireGuard RC opt-in + missing state blocked, initialized state accepted
  without printing keys, block_quic blocked like preflight, user `--singbox`
  path never executed, version always `UNKNOWN`, missing/non-executable binary
  blocked, typed report serde roundtrip.
- `tests/gateway_runtime_contract.rs`: real WireGuard start holds the durable
  lease and blocks a competing transport; stop releases; concurrent real
  WireGuard starts grant exactly one owner; loser can start after winner stops.
- `tests/gateway_compat_contract.rs`: explicit WireGuard RC start, SingBox
  conflict while held, repeated lease switch/rollback (`SingBox→WireGuard→
  SingBox`) preserves `peers.json` bytes, device registry rows (both
  transports/identity sources), SQLite capture rows, and leaves default
  `LEGACY_DEFAULT_TRANSPORT=SingBox`.
- `tests/gateway_lease_contract.rs`: cross-process `flock` exclusivity with a
  helper process (ignored helper invoked by `--exact`).
- `minimal/src/gateway_doctor.rs` tests: rendering never turns `UNKNOWN` into
  `OK`; explicit/default transport parsing rejects unknown values.
- `minimal/src/core_parity_tests.rs`: maturity/labels parity and default
  unchanged.
- Existing regressions preserved: engine root/state ownership and recovery
  tests, `min50_review`, `min51_review`, `runtime_contract`, fake transport
  lifecycle/capability/snapshot tests, MIN-49 gateway lifecycle contract.

## 6. W6 — Local verification evidence

Evidence directory: `docs/status/evidence/min29/` (see `gates.txt` and
`MANIFEST.sha256`).

| Gate | Result |
| --- | --- |
| `cargo test --locked --manifest-path crates/Cargo.toml` | exit 0: core 3+18, engine unit 167 passed/6 ignored (including 7 new doctor + 6 new lease tests), engine_contract 5, gateway_compat_contract 1, gateway_lease_contract 1 passed/1 helper ignored, gateway_runtime_contract 3, min50_review 5, min51_review 8, runtime_contract 2, doc-tests 0 |
| `cargo clippy --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings` | exit 0 |
| `cargo fmt --manifest-path crates/Cargo.toml --check` | exit 0 |
| `cargo test --locked --manifest-path minimal/Cargo.toml` | exit 0: 43 passed, 0 failed, 0 ignored |
| `cargo clippy --locked --manifest-path minimal/Cargo.toml --all-targets --no-deps -- -D warnings` | exit 0 |
| `cargo build --release --locked --manifest-path minimal/Cargo.toml` | exit 0 |
| `sh crates/proxybot-engine/scripts/check-boundary.sh` | exit 0 (`ENGINE BOUNDARY CHECK OK`) |
| `sh crates/proxybot-core/scripts/check-boundary.sh` | exit 0 (`BOUNDARY CHECK OK`) |
| `docs/status/evidence/min29/lite-gateway-compat-smoke.py <release binary>` | exit 0: **58 PASS**, `MIN29_GATEWAY_COMPAT_SMOKE_PASS` (help/doctor labels, no user-path execution, no key leak, WireGuard start holds lease, SingBox start refused while active, status undisturbed, stop releases, default remains SingBox, explicit SingBox rollback selection, peers.json unchanged) |
| `docs/status/evidence/min49/lite-gateway-cli-smoke.py <release binary>` | exit 0: **27 PASS**, `MIN49_GATEWAY_CLI_SMOKE_PASS` (existing gateway CLI/daemon regression) |
| `docs/status/evidence/min48/lite-runtime-smoke.py <release binary>` | exit 0: **27 PASS**, `LITE_RUNTIME_SMOKE_PASS` (Lite runtime regression) |
| `node minimal/web/ui-regression.test.cjs` | exit 0: **9 passed** (updated WireGuard RC/Beta labels) |
| Targeted `rustfmt --check` on changed non-drift minimal files | exit 0 for `gateway_doctor.rs`, `gateway_run.rs`, `wireguard_daemon.rs`, `web.rs`, `core_parity_tests.rs` |

**Minimal fmt note:** `cargo fmt --manifest-path minimal/Cargo.toml --check`
still exits 1 for **pre-existing** drift in `src/main.rs` (11 hunks),
`src/maintenance.rs` (10), `src/sniff.rs` (3), and `src/tun_probe.rs` (4) —
28 hunks total. `main.rs` had the same 11 hunks before this change; the
MIN-29 help/doctor hunks follow the existing surrounding style and add no new
drift file. Full `cargo fmt` was intentionally not run on minimal to avoid
reformatting unrelated files. Details are in
`docs/status/evidence/min29/minimal-fmt-pre-existing.txt` and targeted fmt
outputs.

## 7. Residual risks and limits

- **No default change claim:** MIN-29 keeps `LEGACY_DEFAULT_TRANSPORT=SingBox`
  and the CLI default `"singbox"`. The default Release is not described as free
  of root/TUN/pf/sing-box; MIN-26 owns any default switch/GA decision. The
  migration matrix documents the future boundary only.
- **No physical-device acceptance:** no MIN-24 claim; the WireGuard RC or
  SingBox Beta paths were not revalidated on physical phones/browsers here.
- **Root/launchd live start not exercised:** the local environment ran as a
  non-root user; the real root sing-box supervisor, pf/TUN installation and
  LaunchDaemon start were not live-started. Existing root/ownership/recovery
  unit tests remain and the doctor reports root/pf/TUN as Blocked/Warning/
  Unknown honestly.
- **Doctor cannot verify sing-box version/build tags** without executing the
  external binary; it always reports `singbox_version_compatibility=UNKNOWN`
  with operator instructions. Startup still performs `sing-box check` under
  root. TUN creation is likewise verified only by a real root start.
- **Lease file location:** `/tmp/proxybot-gateway-backend.lease` is shared
  across users so the root supervisor and unprivileged daemon can arbitrate.
  It is `0666` metadata-only, opened with `O_NOFOLLOW` and regular-file checks;
  a foreign/stale unreadable file yields `Unavailable`/`Unknown`/not-ready, not
  success. A local user able to hold the lock can deny a start (same-host
  DoS surface of any `/tmp` advisory lock); this is documented in the migration
  doc. `flock` is released automatically on process crash; a stale record is
  ignored when free.
- **Rare start-race wait:** if a third party acquires the durable lease between
  the engine start pre-check and the supervisor's acquisition, the supervisor
  fails; the wait loop detects a conflicting WireGuard lease and breaks early,
  but other early supervisor failures without a state file can still wait the
  existing 20s start deadline. Exclusivity is still enforced atomically.
- **Doctor is diagnostic:** it does not start/stop a gateway, acquire the
  durable lease, create TUN/pf state, or execute user paths. `start` still runs
  its own authoritative preflight and lease acquisition.
- **Not changed:** cmux MIN-39 `store.rs`/`api.rs`/profile/`run_start`, desktop/
  Rune, release/tag/Linear workflows, and MIN-24 physical validation. No push
  or release action was taken.

Wait for supervisor review after this delivery.
