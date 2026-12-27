# MIN-49 (PB2-D1b3) — engine-owned Gateway runtime, handoff registry and WireGuard/sing-box lifecycle

- **Date:** 2026-12-27
- **Branch / worktree:** `claude/pb2-d1b3-gateway-runtime` at
  `.agents/worktrees/claude-pb2-d1b3-gateway-runtime`
- **Base:** `main@b37cd0e` (MIN-48 accepted; MIN-48 commits `64e4a76` / `e30eb21` /
  `b37cd0e` are on main). No main push, Linear state change, tag or Release; no desktop/Rune
  or DeepSeek MIN-51 review worktree changes.
- **Status:** owning slice implemented and locally verified; **MIN-49 remains In Progress
  pending supervisor review/merge** (not marked Done).
- **Delivery commit:** the commit that adds this file (SHA reported to the supervisor).

## 0. Result

`proxybot-engine` now owns the reusable Gateway runtime and its tests, while `minimal/`
retains CLI argument parsing/entrypoints, embedded Web UI, install/update/uninstall
maintenance, platform shim re-exports and thin compatibility adapters that delegate to
the engine. The four files in `gateway::handoff`, `gateway::wireguard_peer`,
`gateway::singbox_config` and `gateway::ui` compile on all platforms (non-macOS status
truthfully reports `unsupported`); the macOS Gateway Beta platform stack
(`gateway::run`, `launchd`, `pf`, `transport`, `wireguard_runtime`, `wireguard_daemon`)
is compiled only under `#[cfg(target_os = "macos")]`. No Windows Gateway support is
fabricated. The engine does not depend on Rune, axum/Web UI types, embedded Lite assets,
or `clap`; `libc` is a macOS-only dependency.

## 0.1 Merge of main@cc28c50 (MIN-52) and supervisor F1 follow-up

- **Merge:** `main@cc28c50` (MIN-52 runtime tunnel/CA/SNI/body hardening) was merged into
  this branch at commit `a4127aa`. The only conflict, `minimal/src/wireguard_runtime.rs`,
  was resolved by keeping the engine thin re-export and porting MIN-52's test CA private
  key adaptation into `crates/proxybot-engine/src/gateway/wireguard_runtime.rs`:
  `tls-e2e-ca` and `tls-soak-ca` tests now read persisted `ca.key` (`ca_key_pem`) instead
  of the now-private `CaMaterial.key_pem`; the MIN-52 change in
  `crates/proxybot-engine/tests/runtime_contract.rs` is preserved. `min51_review` (8
  passed) and all moved engine tests pass after the merge.
- **F1 host/sidecar executable injection (no implicit `current_exe`):**
  - `gateway::run::StartOptions` carries explicit `host_program`; `gateway::run::start`
    consumes it and returns typed `GatewayStartOutcome`; `supervisor_command(program, …)`
    is a public tested Command builder. The engine never calls
    `std::env::current_exe` and rejects an empty injected program.
  - `gateway::transport::SingBoxOptions` has `host_program` (empty rejected before
    start/install); `SingBoxTransport::start_with_outcome` passes it through;
    `install_service`/`uninstall_service` return typed launchd outcomes.
  - `gateway::wireguard_daemon::start_detached(program, options, policy)` takes explicit
    host program and returns `WireGuardStartOutcome`; `daemon_command(program, …)` is a
    public tested Command builder; empty program is rejected before preflight/spawn.
  - `gateway::launchd::install(program, args)` takes explicit host program and returns
    `LaunchdInstallOutcome`; `render_plist(program, args)` and `service_arguments(args)`
    are public tested builders preserving ProgramArguments order/flags.
  - Minimal CLI adapters resolve `std::env::current_exe()` at the host boundary and pass
    it in (main `SingBoxOptions.host_program`; minimal `launchd::install`;
    minimal `wireguard_daemon::start_detached`). Rune/other hosts can pass a bound CLI
    sidecar path instead.
  - Engine boundary script now additionally fails if `std::env::current_exe` appears
    anywhere in `crates/proxybot-engine/src`.
- **Typed/programmatic engine results; CLI text moved to minimal adapters:**
  - Engine returns `GatewayStartOutcome` (`Started{…}` / `DelegatedToLaunchd{…}` with
    warnings), `GatewayStopOutcome` (`NotRunning` / `AlreadyStopped` /
    `Stopped{stale_recovery}`), `GatewayStatusReport`/`GatewayStatusDetails`,
    `LaunchdInstallOutcome`/`LaunchdUninstallOutcome`/`LaunchdStartOutcome`,
    `WireGuardStartOutcome`/`WireGuardStopOutcome`/`WireGuardDaemonStatus`, and
    `PfInstallOutcome`/`PfUninstallOutcome`.
  - Engine Gateway non-test paths contain no `println!`/`eprintln!` (daemon write-state
    errors use `tracing::error!`); all human CLI output/status/summary formatting lives in
    `minimal/src/{gateway_run,gateway,launchd,wireguard_daemon}.rs`, preserving existing
    CLI wording/ordering (confirmed by release CLI and runtime smokes).
  - `gateway::wireguard_daemon::status_lines` display formatting moved to minimal; two
    display-formatting tests moved to minimal, while engine keeps typed daemon state
    tests; engine `gateway::run` status test uses typed report fields.
- **New builder/injection regression tests (engine):**
  - `gateway::run::tests::supervisor_command_uses_injected_host_program_and_preserves_argv`,
    `start_rejects_missing_host_program_injection`;
  - `gateway::launchd::tests::render_plist_uses_injected_host_program_and_preserves_service_args`,
    `install_rejects_missing_host_program_injection`;
  - `gateway::wireguard_daemon::tests::daemon_command_uses_injected_host_program_and_preserves_argv`,
    `start_detached_rejects_missing_host_program_injection`.
- **Minimal adapter tests:** `wireguard_daemon::tests` retain status formatting policy/
  legacy-counter truth coverage moved with the formatter; Lite CLI smoke now also starts,
  checks status of, and stops a detached WireGuard gateway daemon through the injected
  host executable (no self-spawn path ambiguity).

## 1. Migrated assets / engine ownership

| Asset | Engine module | Minimal adapter / CLI remainder |
| --- | --- | --- |
| Platform data-dir/LAN/`ps` locale helpers | `src/platform.rs` | `minimal/src/platform.rs` re-exports `data_dir`, `lan_ip`, `open_browser`, `passthrough_path`, `configure_ps_command` |
| Authenticated handoff key file, signing/verification, in-memory registry, redaction, `VerifiedPeer`/`HandoffProvider` impls | `gateway/handoff.rs` (all platforms; `chmod`/owner cfg by OS) | `minimal/src/gateway_handoff.rs` re-exports engine types; no duplicate crypto/signing implementation |
| WireGuard peer manager: X25519 keys, config validation, state persistence/permissions, peer lifecycle (add/reissue/rotate/revoke/server rotate), endpoint hints, device config/QR generation, runtime material | `gateway/wireguard_peer.rs` (all platforms; Unix permissions cfg) | `minimal/src/wireguard_peer.rs` keeps `clap` `QrOutputMode`/`PeerCliArgs`/`PeerCommand`, CLI rendering/`run_peer_cli` and CLI parse tests; core manager/QR/state tests moved engine |
| Native WireGuard data plane: boringtun + smoltcp TCP/UDP DNS relay, bounded handoff/pending queues, traffic policy/counters, local transparent handoff, runtime start/stop/join | `gateway/wireguard_runtime.rs` (`cfg(target_os = "macos")`) | `minimal/src/wireguard_runtime.rs` re-exports engine module for core parity compatibility |
| WireGuard daemon process: private 0700/0600 state/log dirs, symlink/owner rejection, PID ownership canonical `ps` locale/TZ, detached start/stop with SIGTERM→SIGKILL revalidation, sanitized state | `gateway/wireguard_daemon.rs` (`cfg(target_os = "macos")`) | `minimal/src/wireguard_daemon.rs` keeps `clap` `DaemonArgs` and converts to engine `DaemonOptions` |
| sing-box config builder: CIDR/device validation, per-device signed handoff headers, rule ordering, QUIC policy | `gateway/singbox_config.rs` (all platforms; pure builder) | `minimal/src/singbox_config.rs` keeps `clap` `SingboxConfigArgs`/`run` output and delegates `build_config*`/`load_devices` |
| Gateway transport contract + backends (`GatewayTransport`, `HandoffRequest`/`PeerHandoff`, `SingBoxTransport`, `WireGuardTransport`, options/snapshots) | `gateway/transport.rs` (`cfg(target_os = "macos")`) | `minimal/src/gateway_transport.rs` re-exports engine module |
| Gateway supervisor/lifecycle (`gateway_run`): state lock/atomic writes, PID ownership/revalidation, stale start reconciliation, pf forwarding restore/recovery truth, child termination sequence, exit status, status/snapshot projection, handoff key rotate/cleanup | `gateway/run.rs` (`cfg(target_os = "macos")`) | `minimal/src/gateway_run.rs` keeps `clap` `SuperviseArgs` and conversion; re-exports status/snapshot API |
| launchd service install/uninstall/start/service supervision with partial-failure aggregation and retry-safe uninstall | `gateway/launchd.rs` (`cfg(target_os = "macos")`) | `minimal/src/launchd.rs` keeps `clap` `ServiceArgs`/`InstallServiceArgs` and converts to engine options |
| Legacy pf redirect/NAT rules/install/uninstall/status | `gateway/pf.rs` (`cfg(target_os = "macos")`) | `minimal/src/gateway.rs` re-exports engine pf module |
| Gateway status collection (`current_status`, WireGuard daemon + sing-box supervisor projections, shared core freshness/counter truth) | `gateway/ui.rs` (all platforms; platform probes inside `#[cfg(target_os = "macos")]`) | `minimal/src/gateway_ui.rs` re-exports engine views/`current_status`; Web still calls the same provider |
| Engine/CLI lifecycle/status CLI smoke harness | `crates/proxybot-engine/tests/gateway_runtime_contract.rs` | `minimal/r10b-daemon-soak.sh` now runs the ignored release soak gates from the engine workspace against the release `minimal/target/release/proxybot` binary |

Engine tests moved with the assets: 141 passed / 6 ignored in `cargo test` for the engine
unit suite (including all 13 handoff tests, 21 peer core tests, 5 sing-box builder tests,
12 transport tests, 30 supervisor/recovery tests, 7 launchd tests, 7 daemon tests, 8 UI
status tests, 22 WireGuard runtime tests, 2 platform tests), plus core 2+18, engine
contract 5, MIN-50 regression 5, runtime contract 2 and new Gateway contract 2. Minimal now
has **39 passed, 0 failed, 0 ignored**: CLI/Web/capture/transparent/core parity tests and
the 3 peer CLI tests stay in Lite; the moved tests are not deleted.

## 2. Preserved MIN-40–42 / safety semantics

The moved code is behavior-preserving (same state/snapshot schemas, JSON field order,
error messages and limits), and the migrated tests continue to execute the same
assertions in the engine crate:

- **Supervisor/recovery/process ownership (MIN-3/25/40):** canonical `ps` command with
  `LC_ALL/LANG/LC_TIME=C`, `TZ=UTC`; PID-command/start-token matching; revalidation
  immediately before signals and kill escalation; stale/foreign PID never signalled;
  partial recovery failure retained as `recovery_failed`, stop continues cleanup,
  non-zero diagnostics and retry-safe idempotent stop; child termination sequence;
  handoff key cleanup only for matching instance; private state/config modes.
- **launchd/pf:** plist/install/service/status behavior unchanged; uninstall attempts
  stop, bootout, plist removal independently, reports partial failures, verifies
  post-bootout state and is idempotent/retryable; legacy pf rules/install/uninstall
  rollback unchanged and still clearly marked legacy/unsupported.
- **WireGuard runtime/daemon (MIN-17/25/41):** boringtun handshake/transport and smoltcp
  TCP/UDP DNS relay behavior, explicit fail-closed QUIC/UDP/IPv6 policy, bounded
  handoff/pending queues, slow-sink backpressure, private state/log files 0700/0600,
  symlink/foreign-owner rejection, detached daemon start readiness/stop/timeout,
  SIGTERM→SIGKILL identity revalidation, truthful live/stale/unknown counters and port
  release; peer key reissue/rotate/revoke and server rotation/reissue requirements.
- **sing-box/transport:** device validation (duplicate/overlap/client CIDR), signed
  handoff token only in outbound headers with no signing key in config/log/output,
  device rules before generic MITM, explicit `TrafficObservability` policy and
  unknown-vs-zero counters; transport capability/preflight/start/stop/snapshot truth.
- **Status/schema identity:** `GatewayUiStatus`/`GatewaySnapshot` DTO shapes and
  freshness/online-window/counter projections remain core-shared; no SQLite schema,
  identity key or Web/SSE contract change.
- **MIN-40 slowloris/transparent timeouts and MIN-42 supply-chain boundary:** unchanged
  from accepted MIN-48; engine boundary now additionally forbids `clap`, and direct
  dependency allow-list includes boringtun, smoltcp, qrcode, zeroize and macOS-only libc.

## 3. New integration/lifecycle regression gates

- `crates/proxybot-engine/tests/gateway_runtime_contract.rs` (2 passed):
  - `gateway_handoff_rotate_invalidates_old_tokens_and_in_memory_is_one_shot`: handoff
    key generation/rotation invalidates old tokens, new tokens verify, in-memory typed
    handoff is one-shot.
  - `peer_rotate_revoke_and_wireguard_transport_shutdown_releases_port`: peer key
    rotate invalidates old key, revoke removes authorization, server rotation changes
    keys, reopened state retains active peer; `WireGuardTransport` preflight/start/
    status/snapshot/stop transitions through engine API and releases its UDP port.
- `minimal/src/gateway_handoff.rs::lite_adapter_tests::lite_adapter_delegates_handoff_rotation_and_peer_revoke_to_engine`:
  Lite adapter path re-exports engine handoff key rotation and peer revoke semantics.
- Existing Lite CLI tests (`wireguard_peer::tests::cli_parses_global_flags_after_subcommand`,
  `cli_lifecycle_is_persistent_and_never_leaks_device_secrets`,
  `cli_endpoint_override_persists_and_rejects_conflict`) remain in minimal and pass.
- Real release CLI smoke (`evidence/min49/lite-gateway-cli-smoke.txt`, **20 PASS**):
  `gateway peer add/list/rotate-key/rotate-server/endpoint-hints/revoke/server-config`
  and `gateway status` through the migrated engine adapters; secrets stay off stderr/logs.
- Real release runtime smoke (`evidence/min49/lite-runtime-smoke.txt`, **27 PASS**):
  existing MIN-48 HTTP/transparent/WS/TLS capture, CA/Web/status, concurrent burst,
  SIGINT shutdown/port release and restart checks pass against the new binary.

## 4. Release soak gate (reusable)

`minimal/r10b-daemon-soak.sh` now builds the release `minimal` binary and invokes the
engine workspace's ignored `r10b_` release gates with `PROXYBOT_BIN` pointing at it
(previously it pointed at `minimal`'s old test path; the tests now live in
`proxybot-engine`). Default-round local run passed:

- `evidence/min49/r10b-soak-release-gate.txt`: **4 passed, 0 failed, 143 filtered out**
  (`r10b_detached_daemon_key_lifecycle_process_e2e`,
  `r10b_detached_daemon_soak_with_resource_sampling` rounds=16,
  `r10b_tls_mitm_soak_with_resource_sampling` rounds=12,
  `r10b_slow_sink_rounds_soak`), 51.92s release profile, no root/device required.
- Script remains environment-tunable (`R10B_SOAK_ROUNDS`, `R10B_TLS_SOAK_ROUNDS`,
  `R10B_SOAK_SLEEP_MS`, `PROXYBOT_BIN`) and is reusable by CI/release operators.

## 5. Verification (final tree)

| Check | Command | Result |
| --- | --- | --- |
| crates fmt | `cargo fmt --manifest-path crates/Cargo.toml --check` | pass (`crates-fmt.txt`) |
| crates tests | `cargo test --offline --locked --manifest-path crates/Cargo.toml` | core **2+18**; engine unit **149 passed, 6 ignored**; engine_contract 5; gateway_runtime_contract **2**; min50_review 5; **min51_review 8**; runtime_contract 2; 0 failed (`crates-test.txt`, `gateway-runtime-contract-test.txt`) |
| crates clippy | `cargo clippy --offline --locked --manifest-path crates/Cargo.toml --all-targets -- -D warnings` | pass (`crates-clippy.txt`) |
| minimal tests | `cargo test --offline --locked --manifest-path minimal/Cargo.toml` | **41 passed, 0 failed, 0 ignored** (`minimal-test.txt`) |
| minimal clippy | `cargo clippy --offline --locked --manifest-path minimal/Cargo.toml --all-targets -- -D warnings` | pass (`minimal-clippy.txt`) |
| touched minimal adapters fmt | `rustfmt --edition 2021 --config skip_children=true --check` on migrated/rewritten adapters | pass (`minimal-adapters-fmt.txt`) |
| minimal full fmt | `cargo fmt --manifest-path minimal/Cargo.toml --check` | exit 1: pre-existing drift only in 4 untouched files (`main.rs`, `maintenance.rs`, `sniff.rs`, `tun_probe.rs`); no unrelated baseline reformatting (`minimal-fmt-pre-existing.txt`) |
| engine boundary | `sh crates/proxybot-engine/scripts/check-boundary.sh` | `ENGINE BOUNDARY CHECK OK` — normal tree excludes Rune/axum/clap/tauri/desktop; new Gateway runtime deps on allow-list; macOS-only `libc` target allow; source clean; Lite no Rune (`engine-boundary.txt`) |
| core boundary | `sh crates/proxybot-core/scripts/check-boundary.sh` | `BOUNDARY CHECK OK` (`core-boundary.txt`) |
| release build | `cargo build --release --locked --offline --manifest-path minimal/Cargo.toml` | pass; `proxybot 2.1.1` (`release-build.txt`, `cli-version.txt`) |
| runtime smoke | release binary + `evidence/min49/lite-runtime-smoke.py` | **27 PASS**, `LITE_RUNTIME_SMOKE_PASS` (`lite-runtime-smoke.txt`) |
| Gateway CLI smoke | release binary + `evidence/min49/lite-gateway-cli-smoke.py` | **27 PASS**, `MIN49_GATEWAY_CLI_SMOKE_PASS` (`lite-gateway-cli-smoke.txt`): peer lifecycle + status + real `gateway start --transport wireguard` / daemon status / stop through injected host executable |
| release soak gate | `sh minimal/r10b-daemon-soak.sh` | **4 passed**, 151 filtered out, 51.82s (`r10b-soak-release-gate.txt`) |

Local verification only: no hosted CI run, no root pf/TUN/real launchd/sing-box binary
test, no physical device validation, no Windows target compile in this worktree.

## 6. Migrated vs platform remainder / risks

**Migrated into engine:** handoff key/signing/verifier registry, peer/key/state manager,
WireGuard data-plane runtime, WireGuard daemon wrapper, sing-box config builder, Gateway
transport backends, supervisor/recovery/process ownership, launchd/pf integration,
Gateway status collection and platform lookup helpers; all associated unit/integration
tests and release soak tests.

**Remains minimal/platform/host (explicit, not claimed migrated):**
1. CLI parsing and command dispatch (`clap` argument structs, `main.rs`), Web UI/axum and
   embedded `minimal/web/*` assets, install/update/uninstall maintenance flows, package
   scripts/workflows and encrypted secrets/CA lifecycle host wiring.
2. Platform shim is intentionally a thin re-export of engine platform helpers; OS-specific
   data-dir/LAN lookup and browser-opening remain in engine `platform` with clear cfg
   behavior (`macos`/`windows` only; no Gateway claim on Windows).
3. Sniff/tun-probe experimental macOS root tools stay in minimal; the engine Gateway
   modules do not include TUN device creation/packet capture.
4. Actual privileged OS effects (`pfctl`, `sysctl`, `ifconfig`, `route`, `launchctl`,
   `sing-box` process execution, root checks) are compiled macOS-only and validated with
   fake-system/unit tests and root-isolated scripts elsewhere; they are not executed as
   root by these local gates. Legacy pf `--gateway` remains marked unsupported.
5. No Windows Gateway runtime is provided: `gateway_transport`, `wireguard_daemon`,
   `wireguard_runtime`, `gateway_run`, `launchd`, `pf` are `cfg(target_os = "macos")`.
   Portable `handoff`, `wireguard_peer`, `singbox_config` and unsupported status
   projection build on other targets; Windows compile was not run locally.
6. `.github` workflow path filters/workflows were not modified per release/CI boundary;
   the engine checks and soak script are directly runnable locally/CI as documented.
   Existing full minimal fmt drift is limited to 4 untouched baseline files.
7. `minimal/src/gateway_handoff.rs` retains the existing narrow `#[allow(dead_code)]`
   declaration in `main.rs` for MIN-49-owned compatibility accessors; no MIN-49 runtime
   behavior was changed by it.
8. Host executable injection is explicit at every migrated public path; the remaining
   `current_exe` calls live only in the minimal CLI adapters (the expected host boundary).
   The CLI smoke verifies the injected executable path by starting a real detached
   WireGuard daemon through `proxybot gateway start --transport wireguard`; launchd/pf
   root effects still require separate root validation.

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
python3 docs/status/evidence/min49/lite-runtime-smoke.py \
  minimal/target/release/proxybot /tmp/min49-lite-smoke.txt
python3 docs/status/evidence/min49/lite-gateway-cli-smoke.py \
  minimal/target/release/proxybot /tmp/min49-gateway-cli-smoke.txt
sh minimal/r10b-daemon-soak.sh
```
