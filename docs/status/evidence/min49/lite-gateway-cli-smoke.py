#!/usr/bin/env python3
import os, re, subprocess, sys, tempfile
binary, report = sys.argv[1], sys.argv[2]

lines = []
def log(m):
    print(m, flush=True)
    lines.append(m)
def check(cond, msg):
    if not cond:
        raise AssertionError(msg)
    log(f"PASS {msg}")

def run(args, env=None):
    return subprocess.run([binary] + args, capture_output=True, text=True, env=env, timeout=30)

tmp = tempfile.mkdtemp(prefix="proxybot-min49-cli-")
state = os.path.join(tmp, "wireguard", "peers.json")
try:
    r = run(["gateway", "peer", "add", "Alice", "--state", state, "--qr", "none"])
    check(r.returncode == 0, "peer add via migrated engine CLI exits 0")
    check("ONE-TIME WireGuard device delivery" in r.stdout, "peer add emits one-time delivery")
    check("Device private key:" in r.stdout and not r.stdout.strip().endswith("Device private key:"), "peer add includes delivery but script does not print it")
    private_one = re.search(r"Device private key: (\S+)", r.stdout).group(1)
    check(private_one and private_one not in lines[-1], "private key not echoed in summary log")
    check(private_one not in r.stderr, "private key not written to stderr")

    r = run(["gateway", "peer", "list", "--state", state])
    check(r.returncode == 0, "peer list exits 0")
    check("name=Alice" in r.stdout and "status=active" in r.stdout, "peer list shows active peer")
    check(private_one not in r.stdout and private_one not in r.stderr, "peer list omits private key")
    m = re.search(r"- id=(\S+) status=active .* public_key=(\S+)", r.stdout)
    check(m is not None, "peer list exposes id and public key metadata")
    peer_id, public_one = m.group(1), m.group(2)

    r = run(["gateway", "peer", "rotate-key", peer_id, "--state", state, "--qr", "none"])
    check(r.returncode == 0 and "Device private key:" in r.stdout, "peer rotate-key exits 0 with one-time delivery")
    private_two = re.search(r"Device private key: (\S+)", r.stdout).group(1)
    check(private_two != private_one, "peer rotate-key generates a new device key")
    r = run(["gateway", "peer", "list", "--state", state])
    public_two = re.search(r"- id=%s status=active .* public_key=(\S+)" % re.escape(peer_id), r.stdout).group(1)
    check(public_two != public_one, "peer rotate-key invalidates the old public key")

    r = run(["gateway", "peer", "rotate-server", "--state", state])
    check(r.returncode == 0 and "Server key generation: 2" in r.stdout, "server key rotation increments generation")
    check("Reissue required for 1 active peer(s)" in r.stdout, "server rotation reports peers requiring reissue")

    r = run(["gateway", "peer", "endpoint-hints", "--state", state, "--lan-ip", "192.0.2.20"])
    check(r.returncode == 0 and "LAN IP checked: 192.0.2.20" in r.stdout, "endpoint-hints uses detected/override LAN IP")

    r = run(["gateway", "peer", "revoke", peer_id, "--state", state])
    check(r.returncode == 0 and "status=revoked" in r.stdout and "public_key=-" in r.stdout, "peer revoke removes public key from active list")
    r = run(["gateway", "peer", "list", "--state", state])
    check("status=revoked" in r.stdout and public_two not in r.stdout, "revoked peer public key is no longer authorized/listed")

    r = run(["gateway", "peer", "server-config", "--state", state])
    check(r.returncode == 0 and "[Interface]" in r.stdout and "WARNING" in r.stderr, "server-config prints warning and config")
    check(private_one not in r.stdout and private_two not in r.stdout, "server-config does not leak device private keys")

    env = dict(os.environ)
    data_dir = os.path.join(tmp, "data")
    env["PROXYBOT_DATA_DIR"] = data_dir
    env["PROXYBOT_HANDOFF_KEY_FILE"] = os.path.join(tmp, "handoff.json")
    r = run(["gateway", "status"], env=env)
    check(r.returncode == 0 and "gateway: stopped" in r.stdout, "gateway status dispatches through migrated engine status path")

    # Real WireGuard daemon lifecycle: engine start_detached must spawn the
    # injected proxybot host executable (not resolve engine current_exe) and
    # return typed status/stop results printed by the minimal adapter.
    wg_state = os.path.join(tmp, "wireguard-cli-peers.json")
    r = run(["gateway", "peer", "add", "GatewayPeer", "--state", wg_state, "--qr", "none"], env=env)
    check(r.returncode == 0, "initialize WireGuard peer state for daemon lifecycle smoke")
    probe = __import__("socket").socket()
    probe.bind(("127.0.0.1", 0))
    wg_port = probe.getsockname()[1]
    probe.close()
    started = False
    try:
        r = run([
            "gateway", "start", "--transport", "wireguard",
            "--wg-state", wg_state,
            "--wg-handoff", "127.0.0.1:18089",
            "--wg-dns-upstream", "127.0.0.1:1",
            "--wg-bind", "127.0.0.1",
            "--listen-port", str(wg_port),
        ], env=env)
        if r.returncode != 0:
            # peer add accepts --listen-port as a global flag on add; retry by
            # recreating state with the requested port when needed.
            os.remove(wg_state) if os.path.exists(wg_state) else None
            r = run([
                "gateway", "peer", "add", "GatewayPeer", "--state", wg_state,
                "--listen-port", str(wg_port), "--qr", "none",
            ], env=env)
            check(r.returncode == 0, "initialize WireGuard peer state with explicit listen port")
            r = run([
                "gateway", "start", "--transport", "wireguard",
                "--wg-state", wg_state,
                "--wg-handoff", "127.0.0.1:18089",
                "--wg-dns-upstream", "127.0.0.1:1",
                "--wg-bind", "127.0.0.1",
            ], env=env)
        check(r.returncode == 0 and "gateway started (WireGuard)" in r.stdout, "gateway start --transport wireguard spawns injected host executable and prints typed outcome")
        check("UDP 127.0.0.1:" in r.stdout and "peers 1" in r.stdout, "WireGuard daemon start outcome reports bound UDP address and peers")
        started = True
        r = run(["gateway", "status"], env=env)
        check(r.returncode == 0 and "gateway: running" in r.stdout and "transport wireguard" in r.stdout, "gateway status prints migrated WireGuard daemon status")
    finally:
        if started:
            r = run(["gateway", "stop"], env=env)
            check(r.returncode == 0 and "gateway stopped (WireGuard)" in r.stdout, "gateway stop stops owned WireGuard daemon and prints typed outcome")
    r = run(["gateway", "status"], env=env)
    check(r.returncode == 0 and "gateway: stopped" in r.stdout, "gateway status reports stopped after WireGuard daemon shutdown")
    log("MIN49_GATEWAY_CLI_SMOKE_PASS")
finally:
    with open(report, "w") as f:
        f.write("\n".join(lines) + "\n")
    subprocess.run(["rm", "-rf", tmp], check=False)
