#!/usr/bin/env bash
# Root-only, non-interactive macOS Gateway validation for an isolated host.
#
# Intended for an ephemeral GitHub macOS runner (or a disposable local root
# host). It never publishes artifacts/tags. It probes capabilities first, then
# runs:
#   1. the existing non-interactive launchd lifecycle test;
#   2. real PROXYBOT_RECOVERY_FAIL=1 failure/retry/repeated-stop checks;
#   3. crash-after-uninstall with injected recovery failure and retry.
#
# The interactive sleep/Wi-Fi/different-network/phone portions of
# gateway-lifecycle-test.sh are NOT run here. A non-root caller gets a clear
# CAPABILITY_RESULT: FAIL. Use `--dry-run` for a no-op local plan check.
set -u

DRY_RUN=0
if [ "${1:-}" = "--dry-run" ]; then DRY_RUN=1; fi

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
LOG_DIR="${GATEWAY_ROOT_LOG_DIR:-/tmp/proxybot-gateway-root-$(date +%Y%m%d-%H%M%S)}"
BIN="${PROXYBOT_BIN:-$ROOT/minimal/target/release/proxybot}"
SINGBOX="${PROXYBOT_SINGBOX_BIN:-}"
STATE_DIR="/tmp/proxybot-gateway"
STATE_FILE="$STATE_DIR/state.json"
PLIST="/Library/LaunchDaemons/com.proxybot.gateway.plist"
LABEL="com.proxybot.gateway"
ANCHORS="com.apple/proxybot com.apple/proxybot-tun com.apple/proxybot-nat com.apple.proxybot-rdr"
PROBE_ANCHOR="com.apple.proxybot-validation-probe"
PASS=0
FAIL=0
CAPABILITY_OK=1
INITIAL_FORWARDING=""
CLEANUP_OWNED=0
PROBE_ANCHOR_CREATED=0

if [ "$DRY_RUN" = "1" ]; then
  cat <<EOF
DRY RUN: no state or network will be modified.
Repo: $ROOT
Log directory: $LOG_DIR
Binary: $BIN
sing-box: ${SINGBOX:-<unset PROXYBOT_SINGBOX_BIN>}
Would:
  - refuse to run unless uid=0 (root) and an isolated fresh host preconditions hold
  - probe launchd system domain, pfctl query/anchor load, root tun-probe,
    sing-box version, default route, ProxyBot 127.0.0.1:8899 API and utun6 availability
  - run minimal/gateway-launchd-test.sh with a bounded timeout
  - exercise PROXYBOT_RECOVERY_FAIL=1 start -> non-zero stop -> recovery_failed
    diagnostics -> successful retry -> idempotent repeated stop
  - install launchd service, kill -9 the supervisor, run uninstall-service with
    injected recovery failure, verify retained recovery_failed/non-zero, retry
    uninstall-service without injection, and verify pf anchors empty/utun6 gone/
    forwarding=0/Mac HTTPS reachable
  - only after capability/precondition success acquire cleanup ownership, then
    clean up only gateway/pf/service state owned by this validation and write
    logs under the log directory
EOF
  exit 0
fi

if [ "$(id -u)" != "0" ]; then
  echo "CAPABILITY_RESULT: FAIL (requires root; use sudo -n or the isolated-host workflow)"
  exit 2
fi

mkdir -p "$LOG_DIR"
exec > >(tee -a "$LOG_DIR/run.log") 2>&1

section() { echo; echo "========== $* =========="; }
pass() { PASS=$((PASS+1)); echo "PASS: $*"; }
fail() { FAIL=$((FAIL+1)); echo "FAIL: $*"; }

run_timeout() {
  local seconds="$1"
  shift
  if command -v perl >/dev/null 2>&1; then
    perl -e 'alarm shift; exec @ARGV' "$seconds" "$@"
  else
    "$@"
  fi
}

cleanup() {
  local rc=$?
  trap - EXIT INT TERM
  set +e
  section "cleanup"
  if [ "$CLEANUP_OWNED" = "1" ]; then
    if [ -n "${BIN:-}" ] && [ -x "$BIN" ]; then
      run_timeout 60 "$BIN" gateway stop >>"$LOG_DIR/cleanup.log" 2>&1
      run_timeout 60 "$BIN" gateway uninstall-service >>"$LOG_DIR/cleanup.log" 2>&1
    fi
    launchctl bootout "system/$LABEL" >>"$LOG_DIR/cleanup.log" 2>&1
    rm -f "$PLIST"
    for anchor in $ANCHORS "$PROBE_ANCHOR"; do
      pfctl -a "$anchor" -F all >>"$LOG_DIR/cleanup.log" 2>&1
    done
    if [ -n "$INITIAL_FORWARDING" ]; then
      sysctl -w "net.inet.ip.forwarding=$INITIAL_FORWARDING" >>"$LOG_DIR/cleanup.log" 2>&1
    fi
    cp -R /tmp/proxybot-gateway "$LOG_DIR/gateway-state-cleanup" 2>/dev/null || true
  else
    echo "CLEANUP_SKIPPED: validation never acquired ownership of gateway/service/pf/forwarding state"
    if [ "$PROBE_ANCHOR_CREATED" = "1" ]; then
      pfctl -a "$PROBE_ANCHOR" -F all >>"$LOG_DIR/cleanup.log" 2>&1
      echo "removed only this validation's temporary pf probe anchor"
    fi
  fi
  echo "cleanup finished (owned=$CLEANUP_OWNED); logs: $LOG_DIR"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

section "preconditions and capability probes"
id
sw_vers 2>&1 || true
uname -a 2>&1 || true
INITIAL_FORWARDING="$(sysctl -n net.inet.ip.forwarding 2>/dev/null || true)"
printf '%s\n' "$INITIAL_FORWARDING" >"$LOG_DIR/initial-forwarding"
echo "initial net.inet.ip.forwarding=$INITIAL_FORWARDING"
if [ "$INITIAL_FORWARDING" = "0" ]; then
  pass "initial net.inet.ip.forwarding is 0"
else
  fail "initial net.inet.ip.forwarding is not 0; isolated host must start with forwarding 0"
  CAPABILITY_OK=0
fi

[ -x "$BIN" ] || { fail "proxybot binary missing: $BIN"; exit 2; }
if [ -z "$SINGBOX" ] || [ ! -x "$SINGBOX" ]; then
  fail "sing-box binary missing; set PROXYBOT_SINGBOX_BIN"
  exit 2
fi
for tool in pfctl launchctl sysctl ifconfig curl python3 route; do
  if command -v "$tool" >/dev/null 2>&1; then
    pass "tool available: $tool"
  else
    fail "tool missing: $tool"
    CAPABILITY_OK=0
  fi
done

if launchctl print "system/$LABEL" >/dev/null 2>&1; then
  fail "pre-existing launchd job $LABEL; isolated host required"
  CAPABILITY_OK=0
else
  pass "no pre-existing gateway launchd job"
fi
if [ -e "$PLIST" ]; then
  fail "pre-existing plist $PLIST; isolated host required"
  CAPABILITY_OK=0
fi
if [ -e "$STATE_FILE" ]; then
  fail "pre-existing gateway state $STATE_FILE; isolated host required"
  CAPABILITY_OK=0
fi
if ifconfig utun6 >/dev/null 2>&1; then
  fail "utun6 already exists before testing"
  CAPABILITY_OK=0
else
  pass "utun6 is initially absent"
fi
if curl -fsS -m 3 http://127.0.0.1:8899/api/setup >/dev/null 2>&1; then
  pass "ProxyBot local server API reachable on 127.0.0.1:8899"
else
  fail "ProxyBot local server not reachable; start proxybot start --no-open --lan-ip 127.0.0.1 first"
  CAPABILITY_OK=0
fi

if run_timeout 15 launchctl print system >"$LOG_DIR/launchctl-probe.log" 2>&1; then
  pass "launchd system domain queryable"
else
  fail "launchd system domain query failed"
  CAPABILITY_OK=0
fi

if run_timeout 10 pfctl -s info >"$LOG_DIR/pf-info.log" 2>&1; then
  pass "pfctl query works"
else
  fail "pfctl query failed"
  CAPABILITY_OK=0
fi
printf 'pass in quick on lo0 all\n' >"$LOG_DIR/pf-probe.conf"
if run_timeout 10 pfctl -a "$PROBE_ANCHOR" -f "$LOG_DIR/pf-probe.conf" >"$LOG_DIR/pf-anchor-probe.log" 2>&1; then
  pass "pf anchor load probe"
  PROBE_ANCHOR_CREATED=1
  if run_timeout 10 pfctl -a "$PROBE_ANCHOR" -F all >/dev/null 2>&1; then
    PROBE_ANCHOR_CREATED=0
  else
    fail "pf anchor probe cleanup failed"
    CAPABILITY_OK=0
  fi
else
  fail "pf anchor load probe failed"
  CAPABILITY_OK=0
fi

if route -n get default >"$LOG_DIR/default-route.log" 2>&1; then
  pass "default route is available"
else
  fail "no default route"
  CAPABILITY_OK=0
fi

if run_timeout 25 "$BIN" tun-probe --duration 1 >"$LOG_DIR/tun-probe.log" 2>&1 \
  && grep -q 'tun-probe: created utun' "$LOG_DIR/tun-probe.log"; then
  pass "TUN creation probe (tun-probe created a utun)"
else
  fail "TUN creation probe failed"
  CAPABILITY_OK=0
fi

if run_timeout 15 "$SINGBOX" version >"$LOG_DIR/singbox-version.log" 2>&1; then
  pass "sing-box version command works"
else
  fail "sing-box version command failed"
  CAPABILITY_OK=0
fi

if [ "$CAPABILITY_OK" -ne 1 ]; then
  echo "CAPABILITY_RESULT: FAIL"
  exit 2
fi
echo "CAPABILITY_RESULT: PASS"
CLEANUP_OWNED=1
printf 'owned\n' >"$LOG_DIR/cleanup-owned"
echo "CLEANUP_OWNED: 1 (marker written; only this validation's state may be cleaned)"

section "A. non-interactive launchd lifecycle test"
set +e
run_timeout 420 bash "$ROOT/minimal/gateway-launchd-test.sh" 2>&1 | tee "$LOG_DIR/gateway-launchd-test.out"
LAUNCHD_RC=${PIPESTATUS[0]}
if [ "$LAUNCHD_RC" -eq 0 ]; then
  pass "gateway-launchd-test.sh passed"
else
  fail "gateway-launchd-test.sh rc=$LAUNCHD_RC"
fi
cp -R /tmp/proxybot-gateway "$LOG_DIR/gateway-state-after-launchd" 2>/dev/null || true
LATEST_LAUNCHD="$(ls -dt /tmp/proxybot-launchd-test-* 2>/dev/null | head -1 || true)"
if [ -n "$LATEST_LAUNCHD" ]; then
  cp -R "$LATEST_LAUNCHD" "$LOG_DIR/launchd-test-logs" 2>/dev/null || true
fi
if [ -e "$PLIST" ] || launchctl print "system/$LABEL" >/dev/null 2>&1; then
  fail "launchd test left a plist or loaded job"
else
  pass "launchd test left no plist/loaded job"
fi

section "B. PROXYBOT_RECOVERY_FAIL=1 failure, retry and repeated stop"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-pre-stop.log" 2>&1 || true
run_timeout 60 "$BIN" gateway uninstall-service >"$LOG_DIR/recovery-pre-uninstall.log" 2>&1 || true

# Section A leaves an owned, stopped instance state behind. Remove that old
# state only after confirming nothing from it is running; otherwise
# `gateway start` would consume the injected env while cleaning the old state
# and fail before spawning the new supervisor (making section B test the wrong
# path). This is an isolated ephemeral host and CLEANUP_OWNED is required.
if [ "$CLEANUP_OWNED" != "1" ] || [ "$STATE_DIR" != "/tmp/proxybot-gateway" ]; then
  fail "B reset: refusing to remove state without owned isolated-host guards"
  exit 1
fi
if python3 - "$STATE_FILE" <<'PY'
import json, os, sys
p = sys.argv[1]
if not os.path.exists(p):
    raise SystemExit(0)
d = json.load(open(p))
print("pre-injection state:", d.get("state"))
assert d.get("state") == "stopped", d.get("state")
PY
then
  pass "B reset: pre-injection state is stopped or absent"
else
  fail "B reset: pre-injection state is not stopped/absent"
  exit 1
fi
OLD_PIDS="$(python3 - "$STATE_FILE" <<'PY'
import json, os, sys
p = sys.argv[1]
if os.path.exists(p):
    d = json.load(open(p))
    for key in ("supervisor_pid", "singbox_pid"):
        pid = d.get(key)
        if pid:
            print(pid)
PY
)"
for pid in $OLD_PIDS; do
  if kill -0 "$pid" 2>/dev/null; then
    fail "B reset: recorded pid $pid is still alive; refusing to remove state"
    exit 1
  fi
done
pass "B reset: no recorded supervisor/singbox process is alive"
if pgrep -f 'proxybot gateway supervise' >/dev/null 2>&1 \
  || pgrep -f 'proxybot gateway service' >/dev/null 2>&1 \
  || pgrep -f 'sing-box run -c /tmp/proxybot-gateway' >/dev/null 2>&1; then
  fail "B reset: a gateway/supervise/sing-box process is still present"
  pgrep -fl 'proxybot gateway|sing-box run -c /tmp/proxybot-gateway' 2>/dev/null || true
  exit 1
fi
pass "B reset: no gateway/supervisor/sing-box process remains"
if [ -d "$STATE_DIR" ]; then
  rm -rf "$LOG_DIR/gateway-state-before-injection"
  if ! cp -R "$STATE_DIR" "$LOG_DIR/gateway-state-before-injection"; then
    fail "B reset: could not archive $STATE_DIR"
    exit 1
  fi
  if ! rm -rf "$STATE_DIR"; then
    fail "B reset: could not remove $STATE_DIR"
    exit 1
  fi
fi
if [ -e "$STATE_DIR" ]; then
  fail "B reset: $STATE_DIR still exists after removal"
  exit 1
fi
pass "B reset: archived and removed owned stopped state before injected start"

run_timeout 90 env PROXYBOT_RECOVERY_FAIL=1 PROXYBOT_SINGBOX_BIN="$SINGBOX" \
  "$BIN" gateway start --singbox "$SINGBOX" >"$LOG_DIR/recovery-start.log" 2>&1
START_RC=$?
if [ "$START_RC" -eq 0 ]; then
  pass "injected gateway start succeeded"
else
  fail "injected gateway start rc=$START_RC"
  cat "$LOG_DIR/recovery-start.log"
fi
sleep 1
if python3 - "$STATE_FILE" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert d.get("state") == "running", d.get("state")
PY
then
  pass "state is running after injected start"
else
  fail "state is not running after injected start"
fi
if ifconfig utun6 >/dev/null 2>&1; then
  pass "running: utun6 exists"
else
  fail "running: utun6 missing"
fi
if [ "$(sysctl -n net.inet.ip.forwarding 2>/dev/null)" = "1" ]; then
  pass "running: net.inet.ip.forwarding=1"
else
  fail "running: forwarding not 1"
fi
if [ -n "$(pfctl -a com.apple/proxybot-tun -sr 2>/dev/null || true)" ]; then
  pass "running: com.apple/proxybot-tun anchor has rules"
else
  fail "running: com.apple/proxybot-tun anchor empty"
fi
SUP_PID="$(python3 -c 'import json; print(json.load(open("/tmp/proxybot-gateway/state.json")).get("supervisor_pid") or "")' 2>/dev/null || true)"
SB_PID="$(python3 -c 'import json; print(json.load(open("/tmp/proxybot-gateway/state.json")).get("singbox_pid") or "")' 2>/dev/null || true)"

run_timeout 180 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-first.log" 2>&1
FIRST_STOP_RC=$?
if [ "$FIRST_STOP_RC" -ne 0 ]; then
  pass "injected stop returned non-zero ($FIRST_STOP_RC)"
else
  fail "injected stop unexpectedly returned 0"
fi
if python3 - "$STATE_FILE" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert d.get("state") == "recovery_failed", d.get("state")
errs = d.get("recovery_errors", [])
assert any("PROXYBOT_RECOVERY_FAIL=1" in e for e in errs), errs
PY
then
  pass "state retained recovery_failed + injected error"
else
  fail "recovery_failed diagnostic missing"
  [ -f "$STATE_FILE" ] && cat "$STATE_FILE"
fi
run_timeout 30 "$BIN" gateway status >"$LOG_DIR/recovery-status-first.log" 2>&1 || true
if grep -q "recovery_failed" "$LOG_DIR/recovery-status-first.log" \
  && grep -qi "retry" "$LOG_DIR/recovery-status-first.log"; then
  pass "status reports recovery_failed and retry hint"
else
  fail "status missing recovery_failed/retry hint"
fi
if [ -n "$SUP_PID" ] && kill -0 "$SUP_PID" 2>/dev/null; then
  fail "supervisor pid $SUP_PID still alive after first stop"
else
  pass "supervisor is gone after first stop"
fi
if [ -n "$SB_PID" ] && kill -0 "$SB_PID" 2>/dev/null; then
  fail "sing-box pid $SB_PID still alive after first stop"
else
  pass "sing-box is gone after first stop"
fi

run_timeout 120 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-retry.log" 2>&1
RETRY_STOP_RC=$?
if [ "$RETRY_STOP_RC" -eq 0 ]; then
  pass "retry stop returned 0"
else
  fail "retry stop rc=$RETRY_STOP_RC"
fi
if python3 - "$STATE_FILE" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert d.get("state") == "stopped", d.get("state")
assert not d.get("recovery_errors"), d.get("recovery_errors")
PY
then
  pass "state converged to stopped with no recovery errors"
else
  fail "state did not converge cleanly"
fi

check_clean_network() {
  local phase="$1"
  local anchors_ok=1
  local anchor_out
  local anchor_rc
  for anchor in $ANCHORS; do
    anchor_out="$(pfctl -a "$anchor" -sr 2>/dev/null)"
    anchor_rc=$?
    if [ "$anchor_rc" -ne 0 ]; then
      anchors_ok=0
      echo "pfctl query failed for anchor $anchor rc=$anchor_rc"
    elif [ -n "$anchor_out" ]; then
      anchors_ok=0
      echo "anchor $anchor not empty: $anchor_out"
    fi
  done
  if [ "$anchors_ok" -eq 1 ]; then
    pass "$phase: proxybot pf anchors empty"
  else
    fail "$phase: proxybot pf anchor inspection failed or anchors still populated"
  fi
  if ifconfig utun6 >/dev/null 2>&1; then
    fail "$phase: utun6 remains"
  else
    pass "$phase: utun6 removed"
  fi
  if [ "$(sysctl -n net.inet.ip.forwarding 2>/dev/null)" = "0" ]; then
    pass "$phase: forwarding is 0"
  else
    fail "$phase: forwarding is not 0"
  fi
  local code
  code="$(curl -sS -m 10 -o /dev/null -w '%{http_code}' https://example.com 2>/dev/null || true)"
  if [ "$code" = "200" ]; then
    pass "$phase: Mac HTTPS is reachable"
  else
    fail "$phase: Mac HTTPS code=$code"
  fi
}

check_clean_network "after retry"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-repeat.log" 2>&1
REPEAT_RC=$?
if [ "$REPEAT_RC" -eq 0 ]; then
  pass "repeated stop is idempotent"
else
  fail "repeated stop rc=$REPEAT_RC"
fi

section "C. crash-after-uninstall with injected recovery failure and retry"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/crash-pre-stop.log" 2>&1 || true
run_timeout 60 "$BIN" gateway uninstall-service >"$LOG_DIR/crash-pre-uninstall.log" 2>&1 || true
run_timeout 90 "$BIN" gateway install-service --singbox "$SINGBOX" >"$LOG_DIR/crash-install.log" 2>&1
INSTALL_RC=$?
if [ "$INSTALL_RC" -eq 0 ] && [ -e "$PLIST" ]; then
  pass "service installed for crash test"
else
  fail "service install for crash test rc=$INSTALL_RC"
fi
run_timeout 90 "$BIN" gateway start >"$LOG_DIR/crash-start.log" 2>&1
CRASH_START_RC=$?
if [ "$CRASH_START_RC" -eq 0 ]; then
  pass "service-mode gateway started for crash test"
else
  fail "service-mode gateway start rc=$CRASH_START_RC"
fi
sleep 1
SUP_PID="$(python3 -c 'import json; print(json.load(open("/tmp/proxybot-gateway/state.json")).get("supervisor_pid") or "")' 2>/dev/null || true)"
if [ -n "$SUP_PID" ]; then
  if kill -9 "$SUP_PID" 2>/dev/null; then
    sleep 2
    if kill -0 "$SUP_PID" 2>/dev/null; then
      fail "supervisor pid $SUP_PID still alive after kill -9"
    else
      pass "killed -9 supervisor pid $SUP_PID and confirmed it disappeared"
    fi
  else
    fail "kill -9 failed for supervisor pid $SUP_PID"
    sleep 2
  fi
else
  fail "could not read supervisor pid for crash test"
fi
if python3 - "$STATE_FILE" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert d.get("state") == "running", d.get("state")
PY
then
  pass "crash left stale running state"
else
  fail "crash did not leave stale running state"
fi

run_timeout 120 env PROXYBOT_RECOVERY_FAIL=1 PROXYBOT_SINGBOX_BIN="$SINGBOX" \
  "$BIN" gateway uninstall-service >"$LOG_DIR/crash-uninstall-fail.log" 2>&1
UNINSTALL_FAIL_RC=$?
if [ "$UNINSTALL_FAIL_RC" -ne 0 ]; then
  pass "injected uninstall-service returned non-zero ($UNINSTALL_FAIL_RC)"
else
  fail "injected uninstall-service unexpectedly returned 0"
fi
if [ ! -e "$PLIST" ]; then
  pass "failed uninstall still removed plist"
else
  fail "failed uninstall left plist"
fi
if launchctl print "system/$LABEL" >/dev/null 2>&1; then
  fail "failed uninstall left launchd job loaded"
else
  pass "failed uninstall unloaded launchd job"
fi
if python3 - "$STATE_FILE" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert d.get("state") == "recovery_failed", d.get("state")
errs = d.get("recovery_errors", [])
assert any("PROXYBOT_RECOVERY_FAIL=1" in e for e in errs), errs
PY
then
  pass "failed uninstall retained recovery_failed + injected error"
else
  fail "failed uninstall did not retain recovery_failed diagnostic"
fi

run_timeout 120 "$BIN" gateway uninstall-service >"$LOG_DIR/crash-uninstall-retry.log" 2>&1
UNINSTALL_RETRY_RC=$?
if [ "$UNINSTALL_RETRY_RC" -eq 0 ]; then
  pass "uninstall-service retry returned 0"
else
  fail "uninstall-service retry rc=$UNINSTALL_RETRY_RC"
fi
if [ ! -e "$PLIST" ] && ! launchctl print "system/$LABEL" >/dev/null 2>&1; then
  pass "retry left no plist/loaded job"
else
  fail "retry left plist or loaded job"
fi
check_clean_network "after crash/uninstall retry"
run_timeout 30 "$BIN" gateway status >"$LOG_DIR/final-status.log" 2>&1 || true

section "summary"
echo "PASS=$PASS FAIL=$FAIL"
echo "logs: $LOG_DIR"
if [ "$FAIL" -eq 0 ]; then
  echo "VALIDATION_RESULT: PASS"
  exit 0
fi
echo "VALIDATION_RESULT: FAIL"
exit 1
