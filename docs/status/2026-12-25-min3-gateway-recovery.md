# MIN-3 / PB-02 gateway recovery evidence (2026-12-25)

> Historical note: this evidence was gathered while the **2.0.1 candidate** was
> being prepared. That candidate was never published and is superseded by the
> 2.1.x release line (the 2.1.0 tag produced no Release; 2.1.1 is the current
> recovery candidate); the fixes and verification summarized here remain part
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

## Still required on an isolated root macOS host

Not executed in this environment (uid 501, no root, no isolated host):

```bash
# Gateway lifecycle, TUN/pf/forwarding and Mac network regression:
sudo sh minimal/gateway-lifecycle-test.sh
sudo sh minimal/gateway-launchd-test.sh
sudo sh minimal/gateway-service-lifecycle-test.sh

# Failure/retry injection with a controlled supervisor environment:
# Ensure no LaunchDaemon is installed first (`sudo proxybot gateway
# uninstall-service`) so `gateway start` spawns the direct supervisor; a
# launchd-started service does not inherit this shell's env var. Otherwise set
# the variable on the launchd job or exercise the stale-supervisor stop path.
sudo env PROXYBOT_RECOVERY_FAIL=1 proxybot gateway start
sudo proxybot gateway stop; echo "exit=$?"   # expect non-zero, state recovery_failed
proxybot gateway status                       # expect recovery_failed + errors + retry hint
sudo proxybot gateway stop; echo "exit=$?"   # expect exit 0, state stopped
pfctl -a com.apple/proxybot-tun -sr           # expect empty
ifconfig utun6 2>&1                           # expect no utun6
sysctl -n net.inet.ip.forwarding              # expect 0
curl -sS -m 8 -o /dev/null -w '%{http_code}\n' https://example.com

# Crash-after-uninstall path (isolated host): kill -9 the supervisor, leave
# stale state, then `sudo proxybot gateway uninstall-service`; if recovery is
# injected to fail, confirm non-zero with retained recovery_failed, then retry.
```

Also required before release: physical-device/phone, Windows, and Intel
acceptance are separate workstreams and are not claimed by this document.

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
passed. Real pf/TUN/launchd/root validation remains outstanding as listed
above.
