#!/usr/bin/env python3
"""MIN-29 / GW-R12 release CLI smoke.

Covers: CLI/doctor maturity labels, doctor never executing a user-supplied
sing-box path or printing secrets, explicit WireGuard RC daemon start/stop
holding the engine lease, SingBox start refused while WireGuard is active,
rollback/doctor after stop, and peer-state data preservation.
"""
import hashlib
import os
import re
import socket
import subprocess
import sys
import tempfile

binary, report = sys.argv[1], sys.argv[2]
lines = []


def log(message):
    print(message, flush=True)
    lines.append(message)


def check(condition, message):
    if not condition:
        raise AssertionError(message)
    log(f"PASS {message}")


def run(args, env=None):
    return subprocess.run(
        [binary] + args,
        capture_output=True,
        text=True,
        env=env,
        timeout=60,
    )


def reserve_udp():
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


tmp = tempfile.mkdtemp(prefix="proxybot-min29-cli-")
try:
    # 1. Help/labels: explicit RC opt-in and Beta compatibility; default unchanged.
    r = run(["list"])
    check(r.returncode == 0, "proxybot list exits 0")
    help_text = r.stdout
    check("SingBox (Beta compatibility)" in help_text, "help labels default SingBox as Beta compatibility")
    check("root + user-supplied sing-box, not bundled" in help_text, "help states external sing-box is not bundled")
    check("WireGuard (Release Candidate, opt-in)" in help_text, "help labels WireGuard as Release Candidate opt-in")
    check("Legacy default remains SingBox (Beta compatibility) until the MIN-26" in help_text, "help keeps the legacy default and MIN-26 boundary")
    check("gateway doctor" in help_text, "help lists the compatibility doctor")
    check("Never executes user paths" in help_text, "help states doctor does not execute user paths")

    # 2. Default doctor inspects the unchanged legacy default and never claims
    #    version compatibility as OK.
    r = run(["gateway", "doctor"])
    check(r.returncode == 0, "gateway doctor default exits 0")
    out = r.stdout
    check("default backend: SingBox (Beta compatibility)" in out, "doctor default backend is SingBox Beta compatibility")
    check("effective backend: SingBox (Beta compatibility) (legacy_default)" in out, "doctor reports legacy default selection")
    check("legacy default remains SingBox (Beta compatibility) until the MIN-26 GA decision" in out, "doctor keeps MIN-26 default boundary")
    check("[UNKNOWN] sing-box version compatibility" in out, "doctor marks sing-box version/build tags UNKNOWN")
    check("fully verified: false" in out, "doctor never reports fully verified with UNKNOWN checks")
    check("overall: OK" not in out, "doctor never reports overall OK while checks are UNKNOWN/blocked")

    # 3. A user-supplied --singbox path is stat-ed only, never executed; the
    #    doctor also marks version compatibility UNKNOWN and prints no secret.
    marker = os.path.join(tmp, "user-path-executed.marker")
    fake_singbox = os.path.join(tmp, "fake-sing-box")
    with open(fake_singbox, "w") as handle:
        handle.write("#!/bin/sh\ntouch '%s'\n" % marker)
    os.chmod(fake_singbox, 0o755)
    r = run(["gateway", "doctor", "--transport", "singbox", "--singbox", fake_singbox])
    check(r.returncode == 0, "gateway doctor --transport singbox exits 0")
    check(not os.path.exists(marker), "doctor never executed the user-supplied sing-box path")
    out = r.stdout
    check("[OK] external sing-box binary" in out, "doctor reports executable external binary availability")
    check("not bundled" in out or "does not bundle" in out, "doctor says sing-box is not bundled")
    check("[UNKNOWN] sing-box version compatibility" in out, "doctor keeps version compatibility UNKNOWN")
    check("overall: OK" not in out, "doctor singbox overall is not OK with UNKNOWN checks")

    # 4. Explicit WireGuard RC opt-in doctor: missing state is BLOCKED (not a
    #    fake OK), root is not required, and --block-quic is rejected like start.
    missing_state = os.path.join(tmp, "missing-peers.json")
    r = run(["gateway", "doctor", "--transport", "wireguard", "--wg-state", missing_state])
    check(r.returncode == 0, "gateway doctor --transport wireguard exits 0")
    out = r.stdout
    check("effective backend: WireGuard (Release Candidate, opt-in) (explicit)" in out, "doctor reports explicit WireGuard RC opt-in")
    check("[OK] root privilege" in out, "WireGuard doctor reports root is not required")
    check("[BLOCKED] WireGuard peer state" in out, "missing WireGuard peer state is BLOCKED")
    check("--transport wireguard" in out, "WireGuard doctor shows migration/rollback hints")
    check("migration_and_rollback" in out, "doctor includes migration/rollback check")
    r = run(["gateway", "doctor", "--transport", "wireguard", "--wg-state", missing_state, "--block-quic"])
    check(r.returncode == 0 and "[BLOCKED] block_quic policy" in r.stdout, "WireGuard doctor rejects block_quic like preflight")

    # 5. Initialize peer state; doctor must not print the one-time private key.
    env = dict(os.environ)
    data_dir = os.path.join(tmp, "data")
    env["PROXYBOT_DATA_DIR"] = data_dir
    env["PROXYBOT_HANDOFF_KEY_FILE"] = os.path.join(tmp, "handoff.json")
    wg_state = os.path.join(tmp, "wireguard-cli-peers.json")
    wg_port = reserve_udp()
    r = run([
        "gateway", "peer", "add", "GatewayPeer", "--state", wg_state,
        "--listen-port", str(wg_port), "--qr", "none",
    ], env=env)
    check(r.returncode == 0, "wireguard peer add initializes CLI peer state")
    private_key = re.search(r"Device private key: (\S+)", r.stdout)
    check(private_key is not None, "one-time private key delivery happened for the setup")
    private_key = private_key.group(1)
    r = run(["gateway", "doctor", "--transport", "wireguard", "--wg-state", wg_state], env=env)
    check(r.returncode == 0, "gateway doctor with initialized peer state exits 0")
    check("[OK] WireGuard peer state" in r.stdout, "doctor reports initialized WireGuard peer state OK")
    check(private_key not in r.stdout and private_key not in r.stderr, "doctor never prints the one-time device private key")
    peer_sha_before = hashlib.sha256(open(wg_state, "rb").read()).hexdigest()

    # 6. Real detached WireGuard RC opt-in lifecycle through the release CLI.
    started = False
    try:
        r = run([
            "gateway", "start", "--transport", "wireguard",
            "--wg-state", wg_state,
            "--wg-handoff", "127.0.0.1:18089",
            "--wg-dns-upstream", "127.0.0.1:1",
            "--wg-bind", "127.0.0.1",
        ], env=env)
        check(r.returncode == 0, "gateway start --transport wireguard exits 0")
        check("gateway started (WireGuard)" in r.stdout, "WireGuard start prints typed outcome")
        check("backend WireGuard (Release Candidate, opt-in)" in r.stdout, "WireGuard start prints RC opt-in label")
        started = True

        # While WireGuard owns the engine lease, the default SingBox backend is
        # blocked and must not be started in parallel or disturb WireGuard.
        r = run(["gateway", "doctor"], env=env)
        check(r.returncode == 0, "doctor while WireGuard active exits 0")
        check("[BLOCKED] gateway backend exclusivity lease" in r.stdout, "doctor reports WireGuard lease holds default SingBox")
        check("held by WireGuard (Release Candidate, opt-in)" in r.stdout, "doctor names the WireGuard lease holder")
        check("two backends must never run in parallel" in r.stdout, "doctor reports the exclusivity rule")
        r = run(["gateway", "doctor", "--transport", "wireguard", "--wg-state", wg_state], env=env)
        check("[WARN] gateway backend exclusivity lease" in r.stdout, "WireGuard doctor warns it is already active")
        check("already active" in r.stdout, "WireGuard doctor says selected backend already active")

        r = run(["gateway", "start", "--transport", "singbox", "--singbox", fake_singbox], env=env)
        check(r.returncode != 0, "SingBox start is refused while WireGuard RC is active")
        combined = r.stdout + r.stderr
        check("WireGuard gateway" in combined and "already running" in combined, "SingBox refusal names the active WireGuard backend")
        check("does not disturb" not in combined, "refusal is a plain conflict error")
        r = run(["gateway", "status"], env=env)
        check(r.returncode == 0 and "gateway: running" in r.stdout and "transport wireguard" in r.stdout, "WireGuard remains running after the refused SingBox start")
        r = run(["gateway", "doctor", "--transport", "wireguard", "--wg-state", wg_state], env=env)
        check("held by WireGuard" in r.stdout, "WireGuard still holds the lease after the refused SingBox start")
    finally:
        if started:
            r = run(["gateway", "stop"], env=env)
            check(r.returncode == 0 and "gateway stopped (WireGuard)" in r.stdout, "gateway stop stops the owned WireGuard daemon")

    # 7. Rollback/after-stop: lease released, default still SingBox, peer data
    #    unchanged and readable; explicit singbox doctor shows no lease conflict.
    r = run(["gateway", "status"], env=env)
    check(r.returncode == 0 and "gateway: stopped" in r.stdout, "gateway status reports stopped after WireGuard stop")
    r = run(["gateway", "doctor"], env=env)
    check("[OK] gateway backend exclusivity lease" in r.stdout, "lease is free after WireGuard stop")
    check("effective backend: SingBox (Beta compatibility) (legacy_default)" in r.stdout, "default remains SingBox after rollback/stop")
    check("no explicit --transport: legacy default remains" in r.stdout, "doctor still reports the unchanged legacy default")
    r = run(["gateway", "doctor", "--transport", "wireguard", "--wg-state", wg_state], env=env)
    check("[OK] gateway backend exclusivity lease" in r.stdout, "WireGuard doctor sees the free lease after stop")
    check("[OK] WireGuard peer state" in r.stdout, "WireGuard peer state remains valid after switch/stop")
    peer_list = run(["gateway", "peer", "list", "--state", wg_state], env=env)
    check(peer_list.returncode == 0 and "status=active" in peer_list.stdout, "peer list still shows the active peer after stop")
    peer_sha_after = hashlib.sha256(open(wg_state, "rb").read()).hexdigest()
    check(peer_sha_before == peer_sha_after, "WireGuard peers.json bytes are unchanged by start/stop and doctor")

    r = run(["gateway", "doctor", "--transport", "singbox", "--singbox", fake_singbox], env=env)
    check(r.returncode == 0 and "effective backend: SingBox (Beta compatibility) (explicit)" in r.stdout, "explicit SingBox rollback selection is rendered")
    check("[OK] gateway backend exclusivity lease" in r.stdout, "explicit SingBox rollback sees a free lease after WireGuard stop")
    check("Default remains" not in r.stdout or "default backend: SingBox (Beta compatibility)" in r.stdout, "explicit selection does not flip the default")
    log("MIN29_GATEWAY_COMPAT_SMOKE_PASS")
finally:
    with open(report, "w") as handle:
        handle.write("\n".join(lines) + "\n")
    subprocess.run(["rm", "-rf", tmp], check=False)
