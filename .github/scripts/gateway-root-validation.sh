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
PROFILE_DIR="${GATEWAY_ROOT_PROFILE_DIR:-${PROXYBOT_DATA_DIR:-}}"
STATE_DIR="/tmp/proxybot-gateway"
STATE_FILE="$STATE_DIR/state.json"
PLIST="/Library/LaunchDaemons/com.proxybot.gateway.plist"
LABEL="com.proxybot.gateway"
ANCHORS="com.apple/proxybot com.apple/proxybot-tun com.apple/proxybot-nat com.apple.proxybot-rdr com.apple/proxybot-ipv6-smoke com.apple/proxybot-forward-smoke"
PROBE_ANCHOR="com.apple.proxybot-validation-probe"
PASS=0
FAIL=0
CAPABILITY_OK=1
INITIAL_FORWARDING=""
INITIAL_FORWARDING6=""
INITIAL_PF_ENABLED=""
EXTERNAL_PF_TOKEN=""
PROBE_PF_TOKEN=""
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
    sing-box version, default route, LAN IPv6 prefix summary, ProxyBot
    127.0.0.1:8899 API and utun6 availability
  - run minimal/gateway-launchd-test.sh with a bounded timeout
  - exercise PROXYBOT_RECOVERY_FAIL=1 start -> non-zero stop -> recovery_failed
    diagnostics -> successful retry -> idempotent repeated stop
  - install launchd service, kill -9 the supervisor, run uninstall-service with
    injected recovery failure, verify retained recovery_failed/non-zero, retry
    uninstall-service without injection, and verify pf anchors empty/utun6 gone/
    forwarding=0/Mac HTTPS reachable
  - verify enforced PF (Status Enabled + anchor), profile-bound handoff identity,
    heartbeat fail-closed, supervisor crash/stale stop recovery, repeated
    stop/restart, IPv6 TUN/pf/observer state checks and PF enable-reference
    ownership, with lease/process cleanup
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

pf_status_enabled_now() {
  pfctl -s info 2>&1 | grep -q '^Status: Enabled'
}

pf_status_matches_initial() {
  if [ "$INITIAL_PF_ENABLED" = "1" ]; then
    pf_status_enabled_now
  else
    ! pf_status_enabled_now
  fi
}

lease_probe() {
  python3 - <<'PY'
import fcntl
import os
import sys

path = "/tmp/proxybot-gateway-backend.lease"
if not os.path.exists(path):
    print("free")
    sys.exit(0)
try:
    fd = os.open(path, os.O_RDWR)
except OSError:
    print("unavailable")
    sys.exit(2)
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    print("free")
except BlockingIOError:
    print("held")
finally:
    os.close(fd)
PY
}

state_field() {
  python3 - "$STATE_FILE" "$1" <<'PY'
import json
import sys

try:
    with open(sys.argv[1], encoding="utf-8") as handle:
        state = json.load(handle)
except Exception:
    sys.exit(1)
value = state.get(sys.argv[2])
if value is None:
    sys.exit(1)
if isinstance(value, bool):
    print("true" if value else "false")
else:
    print(value)
PY
}

wait_state_field() {
  local field="$1" expected="$2" timeout="${3:-20}" i
  for i in $(seq 1 $((timeout * 2))); do
    if [ "$(state_field "$field" 2>/dev/null || true)" = "$expected" ]; then
      return 0
    fi
    sleep 0.5
  done
  return 1
}

wait_pf_unhealthy_recovery() {
  local i
  for i in $(seq 1 30); do
    case "$(state_field state 2>/dev/null || true)" in
      exited|stopped|recovery_failed)
        if [ "$(state_field exit_reason 2>/dev/null || true)" = "pf_unhealthy" ]; then
          return 0
        fi
        ;;
    esac
    sleep 0.5
  done
  return 1
}

check_clean_processes_and_lease() {
  local phase="$1"
  if [ "$(lease_probe)" = "free" ]; then
    pass "$phase: backend lease is free"
  else
    fail "$phase: backend lease is still held/unavailable"
  fi
  if pgrep -f 'proxybot gateway supervise' >/dev/null 2>&1 \
    || pgrep -f 'proxybot gateway service' >/dev/null 2>&1 \
    || pgrep -f 'sing-box run -c /tmp/proxybot-gateway' >/dev/null 2>&1; then
    fail "$phase: gateway/supervisor/sing-box process remains"
    pgrep -fl 'proxybot gateway|sing-box run -c /tmp/proxybot-gateway' 2>/dev/null || true
  else
    pass "$phase: no gateway/supervisor/sing-box process remains"
  fi
  if lsof -nP -iTCP -sTCP:LISTEN 2>/dev/null | grep -q 'sing-box'; then
    fail "$phase: sing-box TCP listener remains"
  else
    pass "$phase: no sing-box TCP listener remains"
  fi
  if lsof -nP -iUDP 2>/dev/null | grep -q 'sing-box'; then
    fail "$phase: sing-box UDP listener remains"
  else
    pass "$phase: no sing-box UDP listener remains"
  fi
  if curl -fsS -m 3 http://127.0.0.1:8899/api/setup >/dev/null 2>&1; then
    pass "$phase: Lite server API remains reachable"
  else
    fail "$phase: Lite server API became unreachable"
  fi
}

state_is_clean_stopped() {
  python3 - "$STATE_FILE" <<'PY'
import json
import sys

try:
    with open(sys.argv[1], encoding="utf-8") as handle:
        state = json.load(handle)
except Exception:
    sys.exit(1)
ok = (
    state.get("state") == "stopped"
    and state.get("recovery_status") == "success"
    and not state.get("recovery_errors")
)
sys.exit(0 if ok else 1)
PY
}

flow_state_check() {
  local phase="$1" expected="$2"
  if python3 - "$STATE_FILE" "$phase" "$expected" <<'PY'
import json, sys

path, phase, expected = sys.argv[1], sys.argv[2], sys.argv[3]
try:
    with open(path, encoding="utf-8") as handle:
        state = json.load(handle)
except Exception as error:
    print(f"flow_evidence phase={phase} state_unreadable={error}")
    sys.exit(1)
flow = state.get("flow_evidence")
if not isinstance(flow, dict):
    print(f"flow_evidence phase={phase} missing")
    sys.exit(1)
allowed = {"records", "counters", "freshness", "updated_at_ms"}
unexpected = sorted(set(flow.keys()) - allowed)
if unexpected:
    print(f"flow_evidence phase={phase} unexpected_fields={unexpected}")
    sys.exit(1)
records = flow.get("records")
if not isinstance(records, list) or records:
    print(f"flow_evidence phase={phase} records_present")
    sys.exit(1)
counters = flow.get("counters")
if not isinstance(counters, dict):
    print(f"flow_evidence phase={phase} counters_missing")
    sys.exit(1)
required_keys = {"l3_packets", "l3_bytes", "l4_flows", "l4_packets", "l4_bytes"}
allowed_keys = required_keys | {"per_class"}
if not required_keys.issubset(counters.keys()) or set(counters.keys()) - allowed_keys:
    print(f"flow_evidence phase={phase} counter_keys={sorted(counters.keys())}")
    sys.exit(1)
for key in required_keys:
    value = counters.get(key)
    if value is not None and (
        not isinstance(value, int) or isinstance(value, bool) or value < 0
    ):
        print(f"flow_evidence phase={phase} bad_counter={key}")
        sys.exit(1)
per_class = counters.get("per_class", {})
allowed_classes = {
    "ipv4_tcp_80", "ipv4_tcp_443", "ipv4_tcp_other",
    "ipv4_udp_53", "ipv4_udp_443", "ipv4_udp_other",
    "ipv4_other",
    "ipv6_tcp_80", "ipv6_tcp_443", "ipv6_tcp_other",
    "ipv6_udp_53", "ipv6_udp_443", "ipv6_udp_other",
    "ipv6_icmpv6", "ipv6_other",
}
if not isinstance(per_class, dict) or set(per_class) - allowed_classes:
    print(f"flow_evidence phase={phase} bad_per_class={per_class!r}")
    sys.exit(1)
for class_name, entry in per_class.items():
    if not isinstance(entry, dict) or set(entry.keys()) != {"packets", "bytes"}:
        print(f"flow_evidence phase={phase} bad_per_class_entry={class_name}")
        sys.exit(1)
    for key, value in entry.items():
        if value is not None and (
            not isinstance(value, int) or isinstance(value, bool) or value < 0
        ):
            print(f"flow_evidence phase={phase} bad_per_class_counter={class_name}.{key}")
            sys.exit(1)
freshness = flow.get("freshness")
capture_error = state.get("flow_capture_error")
ok = freshness == expected and capture_error in (None, "")
print(
    f"flow_evidence phase={phase} freshness={freshness} "
    f"l3_packets={counters.get('l3_packets')} l3_bytes={counters.get('l3_bytes')} "
    f"l4_flows={counters.get('l4_flows')} l4_packets={counters.get('l4_packets')} "
    f"l4_bytes={counters.get('l4_bytes')} records=0 "
    f"capture_error={capture_error!r} expected={expected}"
)
sys.exit(0 if ok else 1)
PY
  then
    pass "$phase: flow_evidence freshness=$expected aggregate-only (records empty, no endpoint fields)"
  else
    fail "$phase: flow_evidence freshness=$expected aggregate-only check failed"
  fi
}

ipv6_state_check() {
  local phase="$1"
  if python3 - "$STATE_FILE" "$phase" <<'PY'
import json, sys

path, phase = sys.argv[1], sys.argv[2]
try:
    with open(path, encoding="utf-8") as handle:
        state = json.load(handle)
except Exception as error:
    print(f"ipv6_state phase={phase} state_unreadable={error}")
    sys.exit(1)
local6 = str(state.get("local6") or "")
peer6 = str(state.get("peer6") or "")
cidr6 = str(state.get("cidr6") or "")
tun_active = bool(state.get("ipv6_tun_active"))
routing = bool(state.get("ipv6_routing_active"))
ok = bool(local6) and bool(peer6) and tun_active and local6.startswith("fd50:")
if cidr6:
    ok = ok and routing
else:
    ok = ok and not routing
print(
    f"ipv6_state phase={phase} tun_active={tun_active} "
    f"routing_active={routing} lan_ipv6_present={bool(cidr6)}"
)
sys.exit(0 if ok else 1)
PY
  then
    pass "$phase: IPv6 TUN active; routing flag matches LAN IPv6 availability"
  else
    fail "$phase: IPv6 TUN/routing state is not honest"
  fi
  if ifconfig utun6 2>/dev/null | grep -q "inet6 fd50:726f:7879::1"; then
    pass "$phase: utun6 has isolated IPv6 pair address"
  else
    fail "$phase: utun6 missing isolated IPv6 address"
  fi
  local rules lan6
  rules="$(pfctl -a com.apple/proxybot-tun -sr 2>/dev/null || true)"
  lan6="$(state_field cidr6 2>/dev/null || true)"
  if [ -n "$lan6" ]; then
    if echo "$rules" | grep -E 'route-to.*inet6|inet6.*route-to' | grep -q .; then
      pass "$phase: PF anchor has inet6 route-to rule"
    else
      fail "$phase: PF anchor missing inet6 route-to rule"
    fi
  else
    if echo "$rules" | grep -E 'route-to.*inet6|inet6.*route-to' | grep -q .; then
      fail "$phase: PF anchor has IPv6 route-to despite no LAN IPv6 prefix"
    else
      pass "$phase: PF anchor has no IPv6 route-to (no LAN IPv6 prefix)"
    fi
  fi
}

ipv6_gateway_inject_check() {
  local phase="$1"
  local before after i
  before="$(python3 - "$STATE_FILE" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
c = (d.get("flow_evidence") or {}).get("counters") or {}
print(int(c.get("l3_packets") or 0), int(c.get("l4_flows") or 0), int(c.get("l3_bytes") or 0))
PY
)"
  if run_timeout 30 "$BIN" tun-ipv6-smoke --target-tun utun6 --target-peer fd50:726f:7879::2 --timeout-ms 2000 \
    >"$LOG_DIR/ipv6-gateway-inject.log" 2>&1; then
    pass "$phase: IPv6 inject helper completed"
  else
    fail "$phase: IPv6 inject helper failed"
  fi
  sleep 0.5
  for i in $(seq 1 24); do
    after="$(python3 - "$STATE_FILE" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
c = (d.get("flow_evidence") or {}).get("counters") or {}
print(int(c.get("l3_packets") or 0), int(c.get("l4_flows") or 0), int(c.get("l3_bytes") or 0))
PY
)"
    if [ "$after" != "$before" ]; then
      break
    fi
    sleep 0.25
  done
  if python3 - "$before" "$after" "$phase" <<'PY'
import sys
before = list(map(int, sys.argv[1].split()))
after = list(map(int, sys.argv[2].split()))
ok = after[0] > before[0] and after[1] > before[1] and after[2] > before[2]
print(
    f"ipv6_gateway_inject phase={sys.argv[3]} before_l3_packets={before[0]} "
    f"after_l3_packets={after[0]} before_l4_flows={before[1]} "
    f"after_l4_flows={after[1]} before_l3_bytes={before[2]} after_l3_bytes={after[2]}"
)
sys.exit(0 if ok else 1)
PY
  then
    pass "$phase: injected IPv6 packet increased aggregate flow evidence on production utun6"
  else
    fail "$phase: injected IPv6 packet did not increase production flow evidence"
  fi
}

forward_gateway_probe() {
  local phase="$1" mode="$2" listen_port="$3" log_file="$4" label="$5"
  local listen_ip target_tun
  listen_ip="$(state_field lan_ip 2>/dev/null || true)"
  if [ -z "$listen_ip" ]; then
    fail "$phase: LAN IPv4 address unavailable for IPv4 $label probe"
    return
  fi
  target_tun="$(state_field tun 2>/dev/null || true)"
  if [ -z "$target_tun" ]; then
    fail "$phase: production TUN name unavailable for IPv4 $label probe"
    return
  fi
  if run_timeout 30 "$BIN" tun-forward-smoke \
    --mode "$mode" --listen-port "$listen_port" \
    --target-tun "$target_tun" --target-peer 10.255.0.2 \
    --listen-ip "$listen_ip" --state-file "$STATE_FILE" --timeout-ms 8000 \
    >"$LOG_DIR/$log_file" 2>&1 \
    && grep -q '^TUN_FORWARD_SMOKE_RESULT: PASS$' "$LOG_DIR/$log_file"; then
    pass "$phase: IPv4 $label observed on $target_tun"
  else
    fail "$phase: IPv4 $label probe failed (see $log_file)"
    if [ -f "$LOG_DIR/$log_file" ]; then
      tail -n 40 "$LOG_DIR/$log_file"
    fi
  fi
}

forward_gateway_inject_check() {
  forward_gateway_probe "$1" direct 0 forward-gateway-inject.log \
    "UDP datagram forwarded through production sing-box"
}

forward_gateway_dns_check() {
  forward_gateway_probe "$1" direct 53 forward-gateway-dns.log \
    "UDP/53 metadata datagram forwarded through production sing-box"
}

forward_gateway_quic_direct_check() {
  forward_gateway_probe "$1" direct 443 forward-gateway-quic-direct.log \
    "UDP/443 metadata datagram forwarded under default QUIC policy"
}

forward_gateway_block_quic_check() {
  forward_gateway_probe "$1" blocked-quic 443 forward-gateway-block-quic.log \
    "UDP/443 metadata dropped by --block-quic policy"
}

forward_gateway_ipv6_check() {
  local phase="$1" target_tun
  target_tun="$(state_field tun 2>/dev/null || true)"
  if [ -z "$target_tun" ]; then
    fail "$phase: production TUN name unavailable for IPv6 forward probe"
    return
  fi
  if run_timeout 30 "$BIN" tun-ipv6-smoke \
    --target-tun "$target_tun" --target-peer fd50:726f:7879::2 \
    --forward-check --destination6 fd52:726f:7879::1 \
    --listen-address6 fd52:726f:7879::1 --state-file "$STATE_FILE" --timeout-ms 8000 \
    >"$LOG_DIR/forward-gateway-ipv6.log" 2>&1 \
    && grep -q '^TUN_IPV6_SMOKE_RESULT: PASS$' "$LOG_DIR/forward-gateway-ipv6.log"; then
    pass "$phase: IPv6 UDP metadata datagram forwarded through production sing-box to local IPv6 listener on $target_tun"
  else
    fail "$phase: IPv6 UDP forward probe failed (see forward-gateway-ipv6.log)"
    if [ -f "$LOG_DIR/forward-gateway-ipv6.log" ]; then
      tail -n 40 "$LOG_DIR/forward-gateway-ipv6.log"
    fi
  fi
}

forward_gateway_icmp_check() {
  local phase="$1" target_tun
  target_tun="$(state_field tun 2>/dev/null || true)"
  if [ -z "$target_tun" ]; then
    fail "$phase: production TUN name unavailable for IPv4 ICMP forward probe"
    return
  fi
  if run_timeout 30 "$BIN" tun-icmp-smoke \
    --target-tun "$target_tun" --target-peer 10.255.0.2 \
    --state-file "$STATE_FILE" --timeout-ms 8000 \
    >"$LOG_DIR/forward-gateway-icmp.log" 2>&1 \
    && grep -q '^TUN_ICMP_SMOKE_RESULT: PASS$' "$LOG_DIR/forward-gateway-icmp.log"; then
    pass "$phase: IPv4 ICMP echo request/reply forwarded through production sing-box on $target_tun"
  else
    fail "$phase: IPv4 ICMP forward probe failed (see forward-gateway-icmp.log)"
    if [ -f "$LOG_DIR/forward-gateway-icmp.log" ]; then
      tail -n 40 "$LOG_DIR/forward-gateway-icmp.log"
    fi
  fi
}

start_singbox_profile() {
  local phase="$1"
  run_timeout 120 env PROXYBOT_DATA_DIR="$PROFILE_DIR" PROXYBOT_SINGBOX_BIN="$SINGBOX" \
    "$BIN" gateway start --singbox "$SINGBOX" --client-ip 192.168.3.235 \
    >"$LOG_DIR/recovery-start-${phase}.log" 2>&1
  local rc=$?
  if [ "$rc" -eq 0 ]; then
    pass "start ($phase) returned 0"
  else
    fail "start ($phase) rc=$rc"
  fi
  return "$rc"
}

start_singbox_block_quic_profile() {
  local phase="$1"
  run_timeout 120 env PROXYBOT_DATA_DIR="$PROFILE_DIR" PROXYBOT_SINGBOX_BIN="$SINGBOX" \
    "$BIN" gateway start --singbox "$SINGBOX" --client-ip 192.168.3.235 --block-quic \
    >"$LOG_DIR/recovery-start-${phase}.log" 2>&1
  local rc=$?
  if [ "$rc" -eq 0 ]; then
    pass "start ($phase) returned 0"
  else
    fail "start ($phase) rc=$rc"
  fi
  return "$rc"
}

assert_running_healthy() {
  local phase="$1"
  if run_timeout 30 "$BIN" gateway status \
    >"$LOG_DIR/recovery-status-${phase}.log" 2>&1 \
    && grep -q '^gateway: running' "$LOG_DIR/recovery-status-${phase}.log"; then
    pass "$phase: gateway status reports running"
  else
    fail "$phase: gateway status does not report running"
  fi
  if [ "$(state_field state 2>/dev/null || true)" = "running" ] \
    && [ "$(state_field pf_active 2>/dev/null || true)" = "true" ]; then
    pass "$phase: state=running with pf_active proof"
  else
    fail "$phase: state running/pf_active proof missing"
  fi
  if [ -n "$(state_field pf_enable_token 2>/dev/null || true)" ]; then
    pass "$phase: state retains PF enable reference token"
  else
    fail "$phase: state missing PF enable token"
  fi
  if run_timeout 10 pfctl -s info >"$LOG_DIR/recovery-pf-info-${phase}.log" 2>&1 \
    && grep -q '^Status: Enabled' "$LOG_DIR/recovery-pf-info-${phase}.log"; then
    pass "$phase: PF Status Enabled"
  else
    fail "$phase: PF Status not Enabled"
  fi
  if run_timeout 10 pfctl -a com.apple/proxybot-tun -sr \
    >"$LOG_DIR/recovery-pf-anchor-${phase}.log" 2>&1 \
    && grep -Eq '^[[:space:]]*(pass|block) ' "$LOG_DIR/recovery-pf-anchor-${phase}.log"; then
    pass "$phase: PF anchor has rules"
  else
    fail "$phase: PF anchor empty"
  fi
  if [ "$(sysctl -n net.inet.ip.forwarding 2>/dev/null)" = "1" ]; then
    pass "$phase: forwarding=1"
  else
    fail "$phase: forwarding not 1"
  fi
  if ifconfig utun6 >/dev/null 2>&1; then
    pass "$phase: utun6 present"
  else
    fail "$phase: utun6 missing"
  fi
  if [ "$(lease_probe)" = "held" ] \
    && grep -q '"backend":"singbox"' /tmp/proxybot-gateway-backend.lease 2>/dev/null; then
    pass "$phase: backend lease held by singbox"
  else
    fail "$phase: backend lease not visibly held by singbox"
  fi
  if [ -f "$PROFILE_DIR/gateway-handoff.json" ] \
    && [ "$(stat -f '%Lp' "$PROFILE_DIR/gateway-handoff.json" 2>/dev/null)" = "600" ]; then
    pass "$phase: profile handoff key exists with mode 600"
  else
    fail "$phase: profile handoff key missing or mode not 600"
  fi
  if pgrep -f 'proxybot gateway supervise' >/dev/null 2>&1 \
    && pgrep -f 'sing-box run -c /tmp/proxybot-gateway' >/dev/null 2>&1; then
    pass "$phase: supervisor and sing-box processes present"
  else
    fail "$phase: supervisor or sing-box process missing"
  fi
  flow_state_check "$phase" live
  ipv6_state_check "$phase"
}

assert_clean_stopped() {
  local phase="$1"
  local check_pf="${2:-yes}"
  if run_timeout 30 "$BIN" gateway status \
    >"$LOG_DIR/recovery-status-${phase}-stopped.log" 2>&1 \
    && grep -q '^gateway: stopped' "$LOG_DIR/recovery-status-${phase}-stopped.log"; then
    pass "$phase: gateway status reports stopped"
  else
    fail "$phase: gateway status does not report stopped"
  fi
  if state_is_clean_stopped; then
    pass "$phase: state=stopped recovery=success errors=none"
  else
    fail "$phase: state did not converge to clean stopped"
  fi
  flow_state_check "$phase" stale
  check_clean_network "$phase"
  if [ "$check_pf" = "yes" ]; then
    if pf_status_matches_initial; then
      pass "$phase: PF status restored to initial"
    else
      fail "$phase: PF status differs from initial"
    fi
  else
    pass "$phase: PF status intentionally owned by external reference"
  fi
  check_clean_processes_and_lease "$phase"
  if [ ! -e "$PROFILE_DIR/gateway-handoff.json" ]; then
    pass "$phase: profile handoff key removed"
  else
    fail "$phase: profile handoff key remains"
  fi
}

cleanup() {
  local rc=$?
  trap - EXIT INT TERM
  set +e
  section "cleanup"
  if [ -n "$EXTERNAL_PF_TOKEN" ]; then
    pfctl -X "$EXTERNAL_PF_TOKEN" >>"$LOG_DIR/cleanup.log" 2>&1
    EXTERNAL_PF_TOKEN=""
  fi
  if [ -n "$PROBE_PF_TOKEN" ]; then
    pfctl -X "$PROBE_PF_TOKEN" >>"$LOG_DIR/cleanup.log" 2>&1
    PROBE_PF_TOKEN=""
  fi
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
    if [ -n "$INITIAL_FORWARDING6" ]; then
      sysctl -w "net.inet6.ip6.forwarding=$INITIAL_FORWARDING6" >>"$LOG_DIR/cleanup.log" 2>&1
    fi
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
INITIAL_FORWARDING6="$(sysctl -n net.inet6.ip6.forwarding 2>/dev/null || true)"
printf '%s\n' "$INITIAL_FORWARDING6" >"$LOG_DIR/initial-forwarding6"
echo "initial net.inet6.ip6.forwarding=$INITIAL_FORWARDING6"
if [ "$INITIAL_FORWARDING" = "0" ]; then
  pass "initial net.inet.ip.forwarding is 0"
else
  fail "initial net.inet.ip.forwarding is not 0; isolated host must start with forwarding 0"
  CAPABILITY_OK=0
fi

DEFAULT_IFACE="$(route -n get default 2>/dev/null | awk '/^[[:space:]]*interface:/ {print $2; exit}')"
if [ -n "$DEFAULT_IFACE" ] && ifconfig "$DEFAULT_IFACE" >"$LOG_DIR/ipv6-ifconfig.tmp" 2>/dev/null \
  && python3 - "$DEFAULT_IFACE" "$LOG_DIR/ipv6-probe.log" "$LOG_DIR/ipv6-ifconfig.tmp" <<'PY'
import sys

iface = sys.argv[1]
with open(sys.argv[3], encoding="utf-8") as handle:
    lines = [line.strip() for line in handle if line.strip().startswith("inet6 ")]
usable = []
link_local = 0
for line in lines:
    token = line.split()[1].split("/")[0].split("%")[0]
    if token.lower().startswith("fe80:"):
        link_local += 1
    else:
        usable.append(token)
summary = [
    f"iface={iface}",
    f"inet6_lines={len(lines)}",
    f"link_local={link_local}",
    f"usable_global_or_ula={len(usable)}",
]
with open(sys.argv[2], "w", encoding="utf-8") as handle:
    handle.write("\n".join(summary) + "\n")
print(" ".join(summary))
PY
then
  pass "LAN IPv6 probe recorded (addresses not emitted to artifact)"
else
  echo "LAN IPv6 probe unavailable (no default interface/IPv6)" >"$LOG_DIR/ipv6-probe.log"
  pass "LAN IPv6 probe recorded as unavailable"
fi
rm -f "$LOG_DIR/ipv6-ifconfig.tmp"

[ -x "$BIN" ] || { fail "proxybot binary missing: $BIN"; exit 2; }
if [ -z "$SINGBOX" ] || [ ! -x "$SINGBOX" ]; then
  fail "sing-box binary missing; set PROXYBOT_SINGBOX_BIN"
  exit 2
fi
if [ -z "$PROFILE_DIR" ] || [ ! -d "$PROFILE_DIR" ]; then
  fail "isolated profile missing; set GATEWAY_ROOT_PROFILE_DIR (or PROXYBOT_DATA_DIR) to the profile started with --data-dir"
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
  if grep -q '^Status: Enabled' "$LOG_DIR/pf-info.log"; then
    INITIAL_PF_ENABLED="1"
    echo "initial PF status: Enabled"
  else
    INITIAL_PF_ENABLED="0"
    echo "initial PF status: Disabled"
  fi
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

section "PF command probe (real macOS pfctl output streams)"
PF_ENABLE_OUT="$(mktemp "${TMPDIR:-/tmp}/proxybot-pf-enable-out.XXXXXX")"
PF_ENABLE_ERR="$(mktemp "${TMPDIR:-/tmp}/proxybot-pf-enable-err.XXXXXX")"
PF_INFO_OUT="$(mktemp "${TMPDIR:-/tmp}/proxybot-pf-info-out.XXXXXX")"
PF_INFO_ERR="$(mktemp "${TMPDIR:-/tmp}/proxybot-pf-info-err.XXXXXX")"
run_timeout 10 pfctl -E >"$PF_ENABLE_OUT" 2>"$PF_ENABLE_ERR"
PF_ENABLE_RC=$?
{
  echo "command: pfctl -E"
  echo "exit_code: $PF_ENABLE_RC"
  echo "--- stdout ---"
  sed -E 's/(Token : )[0-9]+/\1[REDACTED]/' "$PF_ENABLE_OUT"
  echo "--- stderr ---"
  sed -E 's/(Token : )[0-9]+/\1[REDACTED]/' "$PF_ENABLE_ERR"
} >"$LOG_DIR/pf-enable-probe.log"
if [ "$PF_ENABLE_RC" -eq 0 ]; then
  PROBE_PF_TOKEN="$(awk '/Token :/ {print $3; exit}' "$PF_ENABLE_OUT" "$PF_ENABLE_ERR")"
  case "$PROBE_PF_TOKEN" in
    ''|*[!0-9]*)
      fail "pfctl -E exit=0 but output has no numeric token"
      PROBE_PF_TOKEN=""
      ;;
    *)
      pass "pfctl -E exit=0 printed a numeric enable token"
      ;;
  esac
  run_timeout 10 pfctl -s info >"$PF_INFO_OUT" 2>"$PF_INFO_ERR"
  PF_INFO_RC=$?
  {
    echo "command: pfctl -s info"
    echo "exit_code: $PF_INFO_RC"
    echo "--- stdout ---"
    cat "$PF_INFO_OUT"
    echo "--- stderr ---"
    cat "$PF_INFO_ERR"
  } >"$LOG_DIR/pf-info-enabled-probe.log"
  if [ "$PF_INFO_RC" -eq 0 ] \
    && grep -q '^Status: Enabled' "$LOG_DIR/pf-info-enabled-probe.log"; then
    pass "pfctl -s info after -E reports Status: Enabled"
  else
    fail "pfctl -s info after -E did not report Status: Enabled"
  fi
  if [ -n "$PROBE_PF_TOKEN" ]; then
    if run_timeout 10 pfctl -X "$PROBE_PF_TOKEN" >"$LOG_DIR/pf-release-probe.log" 2>&1; then
      pass "pfctl -X released the probe enable token"
    else
      fail "pfctl -X could not release the probe enable token"
    fi
    PROBE_PF_TOKEN=""
  fi
  if pf_status_matches_initial; then
    pass "PF status restored to initial after probe release"
  else
    fail "PF status not restored to initial after probe release"
  fi
else
  fail "pfctl -E probe failed (rc=$PF_ENABLE_RC)"
fi
rm -f "$PF_ENABLE_OUT" "$PF_ENABLE_ERR" "$PF_INFO_OUT" "$PF_INFO_ERR"

section "A. non-interactive launchd lifecycle test"
set +e
run_timeout 420 bash "$ROOT/minimal/gateway-launchd-test.sh" 2>&1 | tee "$LOG_DIR/gateway-launchd-test.out"
LAUNCHD_RC=${PIPESTATUS[0]}
if [ "$LAUNCHD_RC" -eq 0 ]; then
  pass "gateway-launchd-test.sh passed"
else
  fail "gateway-launchd-test.sh rc=$LAUNCHD_RC"
fi
LATEST_LAUNCHD="$(ls -dt /tmp/proxybot-launchd-test-* 2>/dev/null | head -1 || true)"
if [ -n "$LATEST_LAUNCHD" ] && [ -f "$LATEST_LAUNCHD/run.log" ]; then
  mkdir -p "$LOG_DIR/launchd-test-logs"
  cp "$LATEST_LAUNCHD/run.log" "$LOG_DIR/launchd-test-logs/run.log" 2>/dev/null || true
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
  if ! rm -rf "$STATE_DIR"; then
    fail "B reset: could not remove $STATE_DIR"
    exit 1
  fi
fi
if [ -e "$STATE_DIR" ]; then
  fail "B reset: $STATE_DIR still exists after removal"
  exit 1
fi
pass "B reset: verified idle and removed owned stopped state before injected start"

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
  if [ -f "$STATE_FILE" ]; then
    python3 - "$STATE_FILE" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
for key in ("state", "recovery_status", "recovery_errors", "exit_code", "exit_signal", "exit_reason"):
    print(f"{key}: {d.get(key)}")
PY
  fi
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
  if [ -n "$INITIAL_FORWARDING6" ]; then
    if [ "$(sysctl -n net.inet6.ip6.forwarding 2>/dev/null)" = "$INITIAL_FORWARDING6" ]; then
      pass "$phase: IPv6 forwarding restored to initial ($INITIAL_FORWARDING6)"
    else
      fail "$phase: IPv6 forwarding differs from initial ($INITIAL_FORWARDING6)"
    fi
  else
    fail "$phase: initial IPv6 forwarding evidence missing"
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

section "D. enforced PF, profile handoff identity, heartbeat, stop/restart and stale crash recovery"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-d-pre-stop.log" 2>&1 || true
run_timeout 60 "$BIN" gateway uninstall-service >"$LOG_DIR/recovery-d-pre-uninstall.log" 2>&1 || true
if [ -e "$PLIST" ] || launchctl print "system/$LABEL" >/dev/null 2>&1; then
  fail "D pre-clean: launchd service still present"
else
  pass "D pre-clean: no launchd service present"
fi

start_singbox_profile "pf-heartbeat"
assert_running_healthy "pf-heartbeat"
ipv6_gateway_inject_check "pf-heartbeat"
forward_gateway_ipv6_check "pf-heartbeat"
forward_gateway_icmp_check "pf-heartbeat"
forward_gateway_inject_check "pf-heartbeat"
forward_gateway_dns_check "pf-heartbeat"
forward_gateway_quic_direct_check "pf-heartbeat"

run_timeout 60 python3 "$ROOT/.github/scripts/gateway_root_handoff_identity_probe.py" \
  --state-file "$STATE_FILE" \
  --profile "$PROFILE_DIR" \
  --proxy-host 127.0.0.1 \
  --proxy-port 8088 \
  --client-ip 192.168.3.235 \
  > >(tee -a "$LOG_DIR/recovery-handoff-identity.log") 2>&1
IDENTITY_RC=$?
if [ "$IDENTITY_RC" -eq 0 ]; then
  pass "profile handoff identity probe passed (valid token verified, forged rejected)"
else
  fail "profile handoff identity probe rc=$IDENTITY_RC"
fi

# Heartbeat must fail closed when the routing anchor disappears.
pfctl -a com.apple/proxybot-tun -F all >"$LOG_DIR/recovery-pf-anchor-flush.log" 2>&1
if wait_pf_unhealthy_recovery; then
  pass "PF anchor loss detected by heartbeat (exit_reason=pf_unhealthy)"
else
  fail "PF anchor loss was not detected by heartbeat"
fi
run_timeout 30 "$BIN" gateway status >"$LOG_DIR/recovery-status-pf-unhealthy.log" 2>&1 || true
if grep -q '^gateway: running' "$LOG_DIR/recovery-status-pf-unhealthy.log"; then
  fail "PF-unhealthy state still reported running"
else
  pass "PF-unhealthy state no longer reports running"
fi
if [ "$(state_field state 2>/dev/null || true)" != "running" ] \
  && [ "$(state_field recovery_status 2>/dev/null || true)" = "success" ]; then
  pass "heartbeat recovery converged without recovery_failed"
else
  fail "heartbeat recovery did not converge cleanly"
fi
flow_state_check "after PF heartbeat recovery" stale
check_clean_network "after PF heartbeat recovery"
if [ "$(lease_probe)" = "free" ]; then
  pass "after PF heartbeat recovery: backend lease is free"
else
  fail "after PF heartbeat recovery: backend lease still held"
fi
if [ ! -e "$PROFILE_DIR/gateway-handoff.json" ]; then
  pass "after PF heartbeat recovery: profile handoff key removed"
else
  fail "after PF heartbeat recovery: profile handoff key remains"
fi
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-pf-heartbeat.log" 2>&1
if [ "$?" -eq 0 ]; then
  pass "stop after PF-heartbeat exited state returned 0"
else
  fail "stop after PF-heartbeat exited state failed"
fi
assert_clean_stopped "after-pf-heartbeat-stop"

# stop -> stop (idempotent) -> start -> stop.
start_singbox_profile "restart-after-stop"
assert_running_healthy "restart-after-stop"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-first-normal.log" 2>&1
if [ "$?" -eq 0 ]; then
  pass "first normal stop returned 0"
else
  fail "first normal stop failed"
fi
assert_clean_stopped "after-first-normal-stop"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-second-normal.log" 2>&1
if [ "$?" -eq 0 ]; then
  pass "second stop is idempotent (rc=0)"
else
  fail "second stop failed"
fi
start_singbox_profile "after-double-stop"
assert_running_healthy "after-double-stop"

# kill -9 supervisor: status must be stale, stop must recover only owned state.
SUP_PID="$(state_field supervisor_pid 2>/dev/null || true)"
if [ -n "$SUP_PID" ] && kill -9 "$SUP_PID" 2>/dev/null; then
  pass "killed -9 supervisor pid $SUP_PID"
else
  fail "could not kill -9 supervisor pid"
fi
sleep 1
if [ "$(state_field state 2>/dev/null || true)" = "running" ]; then
  pass "supervisor crash left stale running state"
else
  fail "supervisor crash did not leave stale running state"
fi
run_timeout 30 "$BIN" gateway status >"$LOG_DIR/recovery-status-stale.log" 2>&1 || true
if grep -q '^gateway: stale' "$LOG_DIR/recovery-status-stale.log"; then
  pass "status reports stale after supervisor crash"
else
  fail "status did not report stale after supervisor crash"
fi
run_timeout 120 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-stale.log" 2>&1
if [ "$?" -eq 0 ]; then
  pass "stale stop recovered supervisor crash state"
else
  fail "stale stop failed"
fi
assert_clean_stopped "after-stale-stop"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-stale-repeat.log" 2>&1
if [ "$?" -eq 0 ]; then
  pass "repeated stop after stale recovery returned 0"
else
  fail "repeated stop after stale recovery failed"
fi

start_singbox_profile "after-stale-stop"
assert_running_healthy "after-stale-stop"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-final.log" 2>&1
if [ "$?" -eq 0 ]; then
  pass "final stop after stale recovery restart returned 0"
else
  fail "final stop after stale recovery restart failed"
fi
assert_clean_stopped "final-after-stale-recovery"

section "D2. --block-quic UDP/443 drop proof (QUIC fallback policy)"
start_singbox_block_quic_profile "block-quic"
assert_running_healthy "block-quic"
if [ "$(state_field block_quic 2>/dev/null || true)" = "true" ]; then
  pass "block-quic: state records block_quic=true"
else
  fail "block-quic: state does not record block_quic=true"
fi
if grep -q 'quic=blocked/uninspected' "$LOG_DIR/recovery-status-block-quic.log"; then
  pass "block-quic: gateway status policy reports quic=blocked/uninspected"
else
  fail "block-quic: gateway status policy missing quic=blocked/uninspected"
fi
forward_gateway_block_quic_check "block-quic"
run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-block-quic.log" 2>&1
if [ "$?" -eq 0 ]; then
  pass "block-quic: stop returned 0"
else
  fail "block-quic: stop failed"
fi
assert_clean_stopped "after-block-quic"

section "E. PF enable reference ownership (preserve an external owner)"
EXTERNAL_PF_TOKEN="$(run_timeout 15 pfctl -E 2>&1 | awk '/Token :/ {print $3; exit}')"
case "$EXTERNAL_PF_TOKEN" in
  ''|*[!0-9]*)
    fail "external pfctl -E did not return a numeric token"
    EXTERNAL_PF_TOKEN=""
    ;;
  *)
    pass "external PF enable reference acquired"
    ;;
esac
if [ -n "$EXTERNAL_PF_TOKEN" ]; then
  if pf_status_enabled_now; then
    pass "external PF reference made PF Status Enabled"
  else
    fail "external PF reference did not enable PF"
  fi
  start_singbox_profile "external-ref"
  assert_running_healthy "external-ref"
  run_timeout 60 "$BIN" gateway stop >"$LOG_DIR/recovery-stop-external-ref.log" 2>&1
  if [ "$?" -eq 0 ]; then
    pass "stop with external PF owner returned 0"
  else
    fail "stop with external PF owner failed"
  fi
  assert_clean_stopped "after-external-ref-stop" "skip-pf"
  if pf_status_enabled_now; then
    pass "stop preserved external PF enable reference (PF still Enabled)"
  else
    fail "stop disabled PF despite external enable reference"
  fi
  run_timeout 15 pfctl -X "$EXTERNAL_PF_TOKEN" >"$LOG_DIR/recovery-pf-external-release.log" 2>&1
  EXT_RELEASE_RC=$?
  EXTERNAL_PF_TOKEN=""
  if [ "$EXT_RELEASE_RC" -eq 0 ]; then
    pass "released external PF enable reference"
  else
    fail "external PF enable reference release rc=$EXT_RELEASE_RC"
  fi
  if pf_status_matches_initial; then
    pass "PF status returned to initial after external reference release"
  else
    fail "PF status did not return to initial after external reference release"
  fi
fi

section "summary"
echo "PASS=$PASS FAIL=$FAIL"
echo "logs: $LOG_DIR"
if [ "$FAIL" -eq 0 ]; then
  echo "VALIDATION_RESULT: PASS"
  exit 0
fi
echo "VALIDATION_RESULT: FAIL"
exit 1
