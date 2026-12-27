#!/usr/bin/env bash
# MIN-61 real arm64 LAN UI evidence gate: verifies Setup, Traffic getting-started
# and in-app guide all render the same reachable physical LAN IP (not TUN
# 198.18.0.1) and canonical CA URLs derived from that IP + ca_port.
# Usage: min61-lan-gate.sh <desktop-binary> <out-dir>
set -euo pipefail
BIN="${1:?usage: min61-lan-gate.sh <desktop-binary> <out-dir>}"
OUT_IN="${2:?usage: min61-lan-gate.sh <desktop-binary> <out-dir>}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
python3 -I - "$BIN" "$OUT" "$ROOT" <<'PY'
import json, os, pathlib, re, socket, subprocess, sys, tempfile

bin_path, out, root = sys.argv[1:4]
out = pathlib.Path(out)
script = pathlib.Path(root) / "desktop/scripts/min54-guide-script.json"

def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port

def host_expected_lan():
    """Derive the expected active physical private LAN IP on this real host."""
    env_override = os.environ.get("MIN61_EXPECTED_LAN_IP", "").strip()
    if env_override:
        return env_override, "env"
    try:
        ifconfig = subprocess.check_output(["ifconfig"], text=True)
    except Exception:
        return None, "unavailable"
    hardware = set()
    try:
        netsetup = subprocess.check_output(
            ["networksetup", "-listallhardwareports"], text=True, stderr=subprocess.DEVNULL
        )
        port = None
        for line in netsetup.splitlines():
            line = line.strip()
            if line.startswith("Hardware Port:"):
                port = line.split(":", 1)[1].strip().lower()
            elif line.startswith("Device:"):
                device = line.split(":", 1)[1].strip()
                if port and any(k in port for k in ("wi-fi", "wifi", "ethernet", " lan")) and "bridge" not in port:
                    hardware.add(device)
    except Exception:
        pass
    candidates = []
    # Re-parse blocks robustly.
    blocks = []
    cur = []
    for line in ifconfig.splitlines():
        if line and not line[0].isspace():
            if cur:
                blocks.append(cur)
            cur = [line]
        elif cur:
            cur.append(line)
    if cur:
        blocks.append(cur)
    for block in blocks:
        name = block[0].split(":", 1)[0]
        flags = block[0].split("flags=", 1)[1].split("mtu", 1)[0] if "flags=" in block[0] else ""
        if "LOOPBACK" in flags or "POINTOPOINT" in flags:
            continue
        if "UP" not in flags or "RUNNING" not in flags:
            continue
        inet = None
        status = None
        for line in block[1:]:
            s = line.strip()
            if s.startswith("inet "):
                inet = s.split()[1]
            elif s.startswith("status:"):
                status = s.split(":", 1)[1].strip()
        if not inet or status == "inactive":
            continue
        if hardware and name not in hardware:
            continue
        octets = inet.split(".")
        if len(octets) != 4:
            continue
        try:
            vals = [int(o) for o in octets]
        except ValueError:
            continue
        private = (
            vals[0] == 10
            or (vals[0] == 172 and 16 <= vals[1] <= 31)
            or (vals[0] == 192 and vals[1] == 168)
        )
        if not private or (vals[0] == 198 and vals[1] in (18, 19)):
            continue
        candidates.append((name, inet))
    if not candidates:
        return None, "no-active-physical-private-interface"
    candidates.sort()
    return candidates[0][1], f"ifconfig:{candidates[0][0]}"

expected_lan, expected_source = host_expected_lan()
if not expected_lan:
    raise SystemExit(f"cannot determine expected physical LAN IP on this host: {expected_source}")

def run(label, size, *, route=None, use_script=False, ca_port=0, at="0.9"):
    env = dict(os.environ)
    env["PB2_BRIDGE_REFRESH_DELAY_MS"] = "0"
    env["PB2_SPIKE_HEARTBEAT_MS"] = "0"
    env["PB2_WORKER_EVENT_REFRESH_MS"] = "10"
    env["PB2_BIND_LOOPBACK"] = "1"
    env["PB2_PROXY_PORT"] = str(proxy_port)
    env["PB2_TRANSPARENT_PORT"] = str(transparent_port)
    env["PB2_WEB_PORT"] = "0"
    env["PB2_CA_PORT"] = str(ca_port)
    env["PB2_DATA_DIR"] = str(profile)
    if route:
        env["PB2_INITIAL_ROUTE"] = route
    args = [bin_path, "--scale", "1", "--theme", "light", "--realtime",
            "--size", size, "--at", at, "--settle",
            "--snap", str(out / f"{label}.png"), "--tree", str(out / f"{label}-tree.json")]
    if use_script:
        args[1:1] = ["--script", str(script)]
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, env=env)
    tree_text = (out / f"{label}-tree.json").read_text()
    tree = json.loads(tree_text)
    assert not tree.get("warnings"), f"{label} tree has warnings: {tree.get('warnings')}"
    assert len(tree.get("elements", [])) > 20, f"{label} tree too small"
    assert "198.18.0.1" not in tree_text, f"{label} exposed TUN benchmark IP as phone address"
    png = out / f"{label}.png"
    assert png.is_file() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{label} PNG invalid"
    return tree_text

proxy_port = free_port()
transparent_port = free_port()
ca_port = free_port()
with tempfile.TemporaryDirectory(prefix="proxybot-min61-lan-") as tmp:
    profile = pathlib.Path(tmp) / "profile"
    # Bootstrap the real engine snapshot/profile once (seed artifacts are scratch).
    run("seed", "920x720", ca_port=ca_port, at="0.8")
    for scratch in ("seed.png", "seed-tree.json"):
        (out / scratch).unlink(missing_ok=True)

    first = run("lan-first-open", "920x720", ca_port=ca_port, at="0.9")
    assert f"HTTP 代理 {expected_lan}:{proxy_port}" in first
    assert f"CA 页面：http://{expected_lan}:{ca_port}/" in first
    for key in ["guide-button", "guide-prompt", "nav-traffic", "nav-devices", "nav-gateway",
                "nav-setup", "bridge-toolbar", "refresh-button", "disconnect-button", "reconnect-button"]:
        assert f'"key": "{key}"' in first, f"first-open tree missing core key {key}"

    guide = run("lan-guide-ca", "920x720", use_script=True, ca_port=ca_port, at="0.9")
    assert f"HTTP 代理：{expected_lan}:{proxy_port}" in guide
    assert f"CA 页面：http://{expected_lan}:{ca_port}/" in guide
    assert f"http://{expected_lan}:{ca_port}/" in guide
    assert "guide-dynamic-http" in guide and "guide-dynamic-ca" in guide
    assert "在设备浏览器打开" in guide

    setup_ca = run("lan-setup-ca", "920x720", route="setup", ca_port=ca_port, at="0.9")
    assert f"lan={expected_lan}" in setup_ca
    assert f"url=http://{expected_lan}:{ca_port}/ca.crt" in setup_ca
    assert f"page=http://{expected_lan}:{ca_port}/" in setup_ca
    assert "d5-ca-summary" in setup_ca and "setup-ports" in setup_ca
    assert "guide-entry-setup" in setup_ca

    setup_no_ca = run("lan-setup-no-ca", "920x720", route="setup", ca_port=0, at="0.9")
    assert f"lan={expected_lan}" in setup_no_ca
    assert "CA：url= · page=" in setup_no_ca
    assert "d5-ca-summary" in setup_no_ca
    assert "http://:0" not in setup_no_ca

print(f"MIN-61 LAN gate ok: expected_lan={expected_lan} ({expected_source}) proxy_port={proxy_port} ca_port={ca_port}",
      ", ".join(str(out / n) for n in [
          "lan-first-open.png", "lan-guide-ca.png", "lan-setup-ca.png", "lan-setup-no-ca.png"]),
      "+ trees")
PY
