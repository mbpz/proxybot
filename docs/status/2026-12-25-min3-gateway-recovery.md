# MIN-3 / PB-02 gateway recovery evidence (2026-12-25)

> Historical note: this evidence was gathered while the **2.0.1 candidate** was
> being prepared. That candidate was never published and is superseded by the
> 2.1.x release line (the 2.1.0 tag produced no Release; 2.1.1 is the current
> published release); the fixes and verification summarized here remain part
> of 2.1.x. Current release status is tracked in
> `docs/status/2026-12-26-release-2.1.1.md`.

Scope: make `gateway stop`, the supervisor, and `gateway uninstall-service`
report process-exit, launchd-cleanup, and network-recovery failures separately;
keep `recovery_failed` state and diagnostics retryable; never return success
while cleanup is incomplete.

## Implemented behavior

- `gateway stop` now has an injectable system boundary (`StopSystem`) and keeps
  the persisted state as `recovery_failed` / `recovery_status=failed`, with the
  aggregated `recovery_errors`, until every cleanup step succeeds. A later stop
  retries the stale path and only writes `stopped` after process termination and
  network recovery both succeed. Failures are returned as errors (non-zero CLI
  exit) and repeated stop on a clean state remains a no-op.
- Process exit (supervisor and orphan sing-box), launchd bootout, plist removal,
  and network recovery are assessed independently. Remaining cleanup steps are
  still attempted after one fails and all failures are returned and logged.
- Network recovery (`pfctl` anchors, forwarding read/write, and the
  `PROXYBOT_RECOVERY_FAIL=1` fault injection) returns every failure instead of
  stopping at the first. Forwarding is still only changed when it is currently
  `1`, preserving a later user/network change.
- The supervisor returns a non-zero result after recording `recovery_failed`
  when graceful stop or child-exit recovery fails, and aggregates child
  termination failures with network recovery failures.
- `gateway start`, `gateway install-service`, and `gateway start-service` no
  longer swallow a failed stale-instance recovery before starting/replacing
  service state.
- `gateway uninstall-service` continues to attempt network recovery, bootout,
  and plist removal after an earlier failure; it verifies that the service is
  no longer loaded and reports bootout/plist/network failures as non-zero.

## Local verification (macOS 27.3.1 arm64, uid 501, non-root)

Commands run in this worktree after the MIN-2 commit (`682d683` after the
2026-12-26 rebase onto `11966dc`; the merged Rust suite was re-run as 37/37):

```text
CARGO_HOME="$PWD/.cache-cargo" cargo test --locked --offline --manifest-path minimal/Cargo.toml
=> 37 passed; 0 failed
CARGO_HOME="$PWD/.cache-cargo" cargo clippy --locked --offline --manifest-path minimal/Cargo.toml --all-targets -- -D warnings
=> passed
node --test minimal/web/curl.test.mjs
=> 7 passed; 0 failed
```

New fault-injection tests cover:

- stale supervisor recovery failure -> non-zero, state `recovery_failed` with
  diagnostics; retry succeeds and only then `stopped`; third stop is idempotent;
- process termination failure + network failure both retained, cleanup continues;
- graceful supervisor recovery failure -> non-zero, state preserved; retry works;
- supervisor ignores SIGTERM -> forced kill path, recovery failure kept retryable;
- supervisor exits without writing a terminal state -> forced cleanup path;
- network recovery keeps flushing every anchor and writing forwarding after an
  individual failure, and skips forwarding when already `0`;
- `uninstall-service` bootout failure, plist removal failure, service still
  loaded after bootout, crash/stale recovery failure followed by retry, and
  idempotent uninstall when service is absent.

These are fake-system unit tests. They do not touch this Mac's real
`/Library/LaunchDaemons`, launchd jobs, TUN interface, pf anchors, or
`net.inet.ip.forwarding`.

## Isolated root macOS validation

### GitHub-hosted ephemeral macOS root run (2026-12-26) — PASS

- **Run:** `workflow_dispatch` run **`51898438567`** completed/success; head
  `88ed0adb18adb4c9b45419fd8f6956ff43767be9` (final workflow tree equals
  `efadbf5` plus the current main docs). Artifact
  **`gateway-root-validation-51898438567-1`** was downloaded and inspected at
  `/private/tmp/gateway-root-validation-88ed`.
- **Environment:** GitHub-hosted ephemeral Apple VM
  `Darwin ... RELEASE_ARM64_VMAPPLE arm64`, macOS **26.7.3** build **25G342**;
  not a physical Mac. After `sudo -n`, uid 0 (root). ProxyBot **2.1.1**;
  test-only sing-box **v1.14.4** revision
  `c005f35300ce76427dc285481ec5695f5b179cd2`, Go 1.26.10, tags
  `with_gvisor,with_quic` (not bundled/published).
- **Capability probe:** `CAPABILITY_RESULT: PASS` — root/sudo, pfctl query,
  pf anchor load/flush, launchd system domain, default route, root
  `tun-probe` created a utun, sing-box version, ProxyBot API, `utun6`
  initially absent, initial `net.inet.ip.forwarding=0`.
- **A — launchd lifecycle:** `minimal/gateway-launchd-test.sh` reported
  `TEST COMPLETE PASS=22 FAIL=0`: bad install rejected/no plist, install without
  autostart, launchd job loaded, explicit start, repeated start rejected,
  exactly one supervisor, kill -9 sing-box → exited with no automatic restart,
  explicit restart, stop → stopped/no restart, forwarding 0, utun6 removed,
  uninstall removed plist/unloaded job, forwarding clean/no utun6, Mac internet.
- **B — recovery injection/retry:** after asserting the Section A state was
  `stopped`/absent and no recorded supervisor/sing-box PID or matching process
  was alive, the owned `/tmp/proxybot-gateway` state was archived and removed
  (artifact `gateway-state-before-injection`). Injected
  `PROXYBOT_RECOVERY_FAIL=1` start reached `running` with `utun6`,
  forwarding=1 and `com.apple/proxybot-tun` anchor rules. First stop returned
  **non-zero 1**, retained `recovery_failed` with the injected error and status
  retry hint, and supervisor/sing-box were gone. Retry stop returned **0** and
  converged to `stopped` with empty `recovery_errors`; anchors were empty,
  utun6 removed, forwarding 0, Mac HTTPS 200. Repeated stop was idempotent.
- **C — crash-after-uninstall/retry:** service install/start with one
  supervisor; kill -9 supervisor confirmed it disappeared and left stale
  `running`. Injected `uninstall-service` returned **non-zero 1**, still
  removed the plist and unloaded the launchd job, and retained
  `recovery_failed` + injected error. Retry `uninstall-service` without
  injection returned **0**; anchors empty, utun6 removed, forwarding 0, Mac
  HTTPS 200.
- **Overall:** `PASS=54 FAIL=0` and `VALIDATION_RESULT: PASS`. Final cleanup
  state: `state=stopped`, `recovery_status=success`, `recovery_errors=[]`;
  cleanup log shows `net.inet.ip.forwarding: 0 -> 0`, no plist, no utun6 and
  empty anchors.
- **First harness attempt (history, not a product failure):** run
  `51897575052` failed in Section B. Section A left an owned stopped state in
  `/tmp/proxybot-gateway`; `PROXYBOT_RECOVERY_FAIL=1 gateway start` consumed the
  env var while recovering that old state and failed before spawning the new
  supervisor. The fix archived/removed the verified-idle owned state before the
  injected start (commit `88ed0ad`), after which run `51898438567` passed. Do not
  record run `51897575052` as a product/Gateway failure.
- **Scope limit:** this hosted ephemeral VM proves the non-interactive root
  lifecycle/pf/TUN/forwarding/recovery/crash-after-uninstall gates only. It is
  **not** a physical Mac, not physical-phone/Windows/Intel acceptance, and not a
  Gateway Beta promotion. Sleep/wake, Wi-Fi/CIDR switch and real-phone browsing
  are still outside automated coverage and remain manual isolated-host checks.

### Still manual on an isolated interactive root host

The non-interactive `gateway-launchd-test.sh` and the injected recovery/crash
paths are now covered by hosted run `51898438567`. The interactive stages still
need an authorized physical/isolated macOS host (a script cannot safely choose
another Wi-Fi or confirm phone browsing on an ephemeral runner):

```bash
# Interactive sleep/wake, Wi-Fi off/on, different network, manual phone checks:
sudo sh minimal/gateway-lifecycle-test.sh
sudo sh minimal/gateway-service-lifecycle-test.sh
```

The earlier manual recovery command sequence (`PROXYBOT_RECOVERY_FAIL=1`
start/stop/retry, `pfctl`/`ifconfig`/`sysctl`/curl checks and crash-after-uninstall)
is retained in the workflow sections above and in the artifact logs; rerun it
only on an isolated host.

Acceptance mapping and observed result for run `51898438567`:

| MIN-3 requirement | Run 51898438567 evidence |
| --- | --- |
| launchd install/start/stop/crash/no-auto-restart/uninstall, bad install, repeated start, single supervisor | A `gateway-launchd-test.sh`: `PASS=22 FAIL=0` |
| real TUN/pf anchor/forwarding + Mac network restored | capability probes + running checks (`utun6`, forwarding=1, anchor rules) + post-stop checks (anchors empty, utun6 gone, forwarding=0, HTTPS 200) in B/C |
| `PROXYBOT_RECOVERY_FAIL=1` visible/retryable failure | B: first stop non-zero 1, `recovery_failed` + injected error, retry hint, supervisor/sing-box gone, retry stop=0 → `stopped`/errors empty |
| repeated stop | B: repeated stop returned 0 |
| crash-after-uninstall, retained `recovery_failed`, retry | C: kill -9 supervisor confirmed gone/stale running; injected uninstall non-zero 1, plist/job removed, retained error; retry uninstall=0 and clean network |
| sleep/wake, Wi-Fi switch/CIDR change, phone browsing | **Not covered by ephemeral workflow** — still requires the manual lifecycle scripts on an isolated interactive root host |

Separate workstreams not claimed by this document: real Mi 10 explicit-proxy
HTTP/HTTPS evidence exists in `docs/status/2026-12-26-physical-android-phone-validation.md`
(explicit proxy only, not Gateway phone path); Windows x64 physical (MIN-9) and
macOS Intel physical (MIN-10) lanes were Canceled by the user due unavailable
hardware — not passed and not pending. The separate external clean ARM64
published-install and macOS System-keychain trust gap was later exercised on a
disposable hosted VM by run `51904935024` (**PASS=87/0**;
`docs/status/2026-12-26-min11-clean-host-validation.md`). Interactive
sleep/Wi-Fi/CIDR and physical-Mac Gateway checks remain open; the clean-host VM
is not a physical Mac.

## Hardening follow-up (2026-12-26)

- Supervisor state now records the supervisor command line and process start
  token; legacy state without those fields falls back to the unique
  `--instance <id>` / `gateway service` command check. The recorded child
  identity remains the instance-specific sing-box config path.
- Every signal to a state-recorded PID (TERM and SIGKILL, stale/forced/start
  cleanup) re-verifies that identity immediately before signalling; the
  TERM-to-SIGKILL escalation re-checks again after the grace wait. Foreign or
  reused PIDs are never signalled, and a killed owned process that survives is
  reported as a retryable `recovery_failed` diagnostic rather than success.
- When a live supervisor reports `recovery_failed` and exits, the same `stop`
  now also attempts remaining sing-box cleanup and network recovery and
  aggregates those errors with the supervisor diagnostics. A stop only marks
  `stopped` after every cleanup step succeeds; otherwise state stays
  `recovery_failed` and a later stop retries. A state file claiming
  `stopped`/success is not trusted alone: the recorded sing-box PID is checked
  independently and cleaned/restored if still owned.
- Added regression tests for foreign PID no-signal, command/start mismatch,
  matching termination, TERM-to-KILL ownership change, kill failure while
  owned, same-stop cleanup after supervisor failure, state-file
  `stopped` with live child, and idempotent retry convergence.
- Follow-up blocker fix: all `ps` reads now force `LC_ALL=C`, `LANG=C`,
  `LC_TIME=C`, `TZ=UTC` through one shared command helper so supervisor start
  tokens are canonical across user locale/timezone (capture and verification
  use the same path). `ps` failure or a missing field for a still-existing PID
  is a verification error (`recovery_failed`, retryable), never `Gone`;
  `pid_exists` uses `kill(pid, 0)` instead of localized `ps` output. Tests
  cover the command environment override, locale-formatted start-token mismatch
  and an optional actual `ps` subprocess comparison under different external
  locale/TZ (the local sandbox blocks `ps`, so that subprocess comparison runs
  only where process spawning is permitted).

Local verification after this hardening: `cargo test --locked --offline`
55 passed; `cargo clippy --locked --offline --all-targets -- -D warnings`
passed. The subsequent GitHub-hosted ephemeral macOS root run `51898438567`
then passed the non-interactive pf/TUN/launchd/recovery/crash-after-uninstall
subset; interactive sleep/Wi-Fi/phone and physical-Mac validation remain
outstanding as listed above.
