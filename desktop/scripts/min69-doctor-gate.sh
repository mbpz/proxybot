#!/usr/bin/env bash
# MIN-69 real arm64 UI gate: Desktop typed backend/bridge read-only
# compatibility_doctor for SingBox (ordinary Wi-Fi-only card) and WireGuard
# (advanced opt-in card), overall + per-check statuses, honest failure fallback.
# Usage: min69-doctor-gate.sh <desktop-binary> <out-dir>
set -euo pipefail
BIN="${1:?usage: min69-doctor-gate.sh <desktop-binary> <out-dir>}"
OUT_IN="${2:?usage: min69-doctor-gate.sh <desktop-binary> <out-dir>}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
python3 -I - "$BIN" "$OUT" <<'PY'
import json, os, pathlib, socket, subprocess, sys, tempfile

bin_path, out = sys.argv[1:3]
out = pathlib.Path(out)

def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port

def element_text(tree, key):
    for element in tree.get("elements", []):
        if element.get("key") == key:
            return element.get("text") or element.get("accessible_name") or ""
    raise AssertionError(f"missing element {key}")

def element_exists(tree, key):
    return any(element.get("key") == key for element in tree.get("elements", []))

proxy_port = free_port()
transparent_port = free_port()

def run(label, size, profile):
    env = dict(os.environ)
    env["PB2_BRIDGE_REFRESH_DELAY_MS"] = "0"
    env["PB2_SPIKE_HEARTBEAT_MS"] = "0"
    env["PB2_WORKER_EVENT_REFRESH_MS"] = "10"
    env["PB2_BIND_LOOPBACK"] = "1"
    env["PB2_PROXY_PORT"] = str(proxy_port)
    env["PB2_TRANSPARENT_PORT"] = str(transparent_port)
    env["PB2_WEB_PORT"] = "0"
    env["PB2_CA_PORT"] = "0"
    env["PB2_DATA_DIR"] = str(profile)
    env["PB2_INITIAL_ROUTE"] = "gateway"
    subprocess.run([bin_path, "--scale", "1", "--theme", "light", "--realtime",
                    "--size", size, "--at", "1.2", "--settle",
                    "--snap", str(out / f"{label}.png"),
                    "--tree", str(out / f"{label}-tree.json")],
                   check=True, stdout=subprocess.DEVNULL, env=env)
    tree_text = (out / f"{label}-tree.json").read_text()
    # Sanitize the ephemeral test profile path before storing evidence.
    tree_text = tree_text.replace(str(profile), "<profile>")
    (out / f"{label}-tree.json").write_text(tree_text)
    tree = json.loads(tree_text)
    assert not tree.get("warnings"), f"{label} tree has warnings: {tree.get('warnings')}"
    assert len(tree.get("elements", [])) > 20, f"{label} tree too small"
    png = out / f"{label}.png"
    assert png.is_file() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{label} PNG invalid"
    return tree, tree_text

observed = {}
with tempfile.TemporaryDirectory(prefix="proxybot-min69-doctor-") as tmp:
    profile = pathlib.Path(tmp) / "profile"
    for label, size in [("gateway-doctor-regular", "920x720"),
                        ("gateway-doctor-narrow", "640x900")]:
        tree, text = run(label, size, profile)
        required_keys = [
            "gateway-page", "gateway-wifi-card", "gateway-wifi-title",
            "gateway-wifi-prerequisites", "gateway-wifi-availability",
            "gateway-wifi-doctor-overall", "gateway-wifi-doctor-check-box",
            "gateway-wifi-doctor-check-privileges",
            "gateway-wifi-fallback", "gateway-wifi-controls",
            "gateway-wireguard-advanced-card", "gateway-wireguard-advanced-title",
            "gateway-wireguard-advanced-note", "gateway-wireguard-doctor-overall",
            "gateway-wireguard-doctor-check-box",
            "gateway-wireguard-doctor-check-wireguard_prerequisites",
            "gateway-wireguard-doctor-fallback",
            "gateway-wireguard-advanced-controls",
        ]
        for key in required_keys:
            assert element_exists(tree, key), f"{label} missing key {key}"
        wifi_check_keys = [
            e.get("key", "") for e in tree.get("elements", [])
            if e.get("key", "").startswith("gateway-wifi-doctor-check-")
            and e.get("key") != "gateway-wifi-doctor-check-box"
        ]
        wireguard_check_keys = [
            e.get("key", "") for e in tree.get("elements", [])
            if e.get("key", "").startswith("gateway-wireguard-doctor-check-")
            and e.get("key") != "gateway-wireguard-doctor-check-box"
        ]
        assert len(wifi_check_keys) == 14, f"{label} expected 14 SingBox doctor checks, got {len(wifi_check_keys)}"
        assert len(wireguard_check_keys) == 10, f"{label} expected 10 WireGuard doctor checks, got {len(wireguard_check_keys)}"
        wifi_overall = element_text(tree, "gateway-wifi-doctor-overall")
        wg_overall = element_text(tree, "gateway-wireguard-doctor-overall")
        wifi_priv = element_text(tree, "gateway-wifi-doctor-check-privileges")
        wg_prereq = element_text(tree, "gateway-wireguard-doctor-check-wireguard_prerequisites")
        wifi_avail = element_text(tree, "gateway-wifi-availability")
        wifi_fallback = element_text(tree, "gateway-wifi-fallback")
        wg_fallback = element_text(tree, "gateway-wireguard-doctor-fallback")
        assert "overall=BLOCKED" in wifi_overall and "effective=singbox" in wifi_overall, wifi_overall
        assert "[BLOCKED]" in wifi_priv, wifi_priv
        assert "overall=BLOCKED" in wg_overall and "effective=wireguard" in wg_overall, wg_overall
        assert "[BLOCKED]" in wg_prereq, wg_prereq
        assert "未就绪" in wifi_avail and "HTTP 代理" in wifi_avail, wifi_avail
        assert "HTTP 代理" in wifi_fallback
        assert "HTTP 代理" in wg_fallback
        assert "overall=OK" not in wifi_overall and "overall=OK" not in wg_overall
        assert "PRIVATE KEY" not in text and "Authorization:" not in text
        assert text.find("gateway-wifi-card") < text.find("gateway-wireguard-advanced-card")
        observed[label] = {
            "size": size,
            "wifi_overall": wifi_overall,
            "wifi_privileges": wifi_priv,
            "wifi_availability": wifi_avail,
            "wireguard_overall": wg_overall,
            "wireguard_prerequisites": wg_prereq,
            "wireguard_fallback": wg_fallback,
        }

(out / "observed-ui-values.json").write_text(json.dumps(observed, ensure_ascii=False, indent=2) + "\n")
print("MIN-69 doctor gate ok:", ", ".join(str(out / n) for n in [
    "gateway-doctor-regular.png", "gateway-doctor-regular-tree.json",
    "gateway-doctor-narrow.png", "gateway-doctor-narrow-tree.json",
    "observed-ui-values.json"]))
PY
