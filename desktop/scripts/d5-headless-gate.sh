#!/usr/bin/env bash
# D5 functional headless gate: real engine temp profile with a seeded device,
# typed Device rename/revoke, Setup CA + real GatewayPeerAdmin one-time peer
# delivery (hidden until explicit show, cleared before the final tree), and the
# real Gateway typed Unsupported control path when no host program is configured.
# Usage: d5-headless-gate.sh <shell-binary> [out-dir]
set -euo pipefail
BIN="${1:?usage: d5-headless-gate.sh <shell-binary> [out-dir]}"
OUT_IN="${2:-desktop/artifacts/d5-headless-gate}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
python3 -I - "$BIN" "$OUT" "$ROOT" <<'PY'
import json, os, pathlib, socket, sqlite3, subprocess, sys, tempfile
bin_path, out, root = sys.argv[1:4]
out = pathlib.Path(out)
script = pathlib.Path(root) / "desktop/scripts/d5-headless-script.json"

def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port

base = ["--size", "920x720", "--scale", "1", "--theme", "light"]

# A packaged Preview resolves its bundled Gateway sidecar next to the app
# executable. Raw cargo/release binaries do not have that sidecar and exercise
# the explicit host-program-not-configured provider error instead.
bundled_sidecar = pathlib.Path(bin_path).parent.parent / "Resources/bin/proxybot"
has_bundled_sidecar = bundled_sidecar.is_file() and os.access(bundled_sidecar, os.X_OK)

def profile_env(profile):
    env = dict(os.environ)
    env.update({
        "PB2_DATA_DIR": str(profile),
        "PROXYBOT_DATA_DIR": str(profile),
        "PB2_BIND_LOOPBACK": "1",
        "PB2_PROXY_PORT": str(free_port()),
        "PB2_TRANSPARENT_PORT": str(free_port()),
        "PB2_SPIKE_HEARTBEAT_MS": "0",
        "PB2_BRIDGE_REFRESH_DELAY_MS": "0",
        "PB2_WORKER_EVENT_REFRESH_MS": "10",
    })
    # Deterministic typed Unsupported/Gateway provider path: the headless gate
    # never configures or launches a host program.
    env.pop("PROXYBOT_GATEWAY_HOST_PROGRAM", None)
    env.pop("PROXYBOT_SINGBOX_PROGRAM", None)
    env.pop("PB2_SPIKE_STATUS_FILE", None)
    return env

with tempfile.TemporaryDirectory(prefix="proxybot-d5-gate-") as tmp:
    tmp = pathlib.Path(tmp)

    def prepare_profile(label):
        # Every case gets a fresh real profile, so repeated scripted Add actions
        # never collide with a peer left by an earlier capture.
        profile = tmp / label / "profile"
        env = profile_env(profile)
        # Bootstrap the real engine schema/CA in the temp profile, then seed one
        # metadata-only verified device row for the real registry query.
        subprocess.run([bin_path, "--snap", str(tmp / f"{label}-seed.png"),
                        "--tree", str(tmp / f"{label}-seed.json"), *base,
                        "--at", "0.2", "--settle"],
                       check=True, stdout=subprocess.DEVNULL, env=env)
        conn = sqlite3.connect(profile / "history.sqlite")
        conn.execute(
            "INSERT INTO devices (device_id, identity_key, transport, identity_source, confidence, "
            "public_key, tunnel_addr, source_ip, display_name, notes, status, network, generation, "
            "instance_id, first_seen_at_ms, last_seen_at_ms, last_session_at_ms, session_count, "
            "revoked_at_ms, created_at_ms, updated_at_ms) "
            "VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            ("dev-d5-gate", "wireguard:dev-d5-gate", "wireguard", "wireguard_peer", "confirmed",
             "fixture-public-key", "10.7.0.2", None, "Phone", "", "active", "en0/home", 1,
             "gw-d5-gate", 1000, 3000, 3000, 3, None, 1000, 1000),
        )
        conn.commit()
        conn.close()
        return profile

    def run_case(label, at, capture=True):
        profile = prepare_profile(label)
        case_env = profile_env(profile)
        status = (out if capture else tmp) / f"{label}-status.json"
        case_env["PB2_SPIKE_STATUS_FILE"] = str(status)
        tree = (out if capture else tmp) / f"{label}-tree.json"
        snap = (out if capture else tmp) / f"{label}.png"
        subprocess.run(
            [bin_path, "--script", str(script), "--snap", str(snap), "--tree", str(tree),
             *base, "--at", at, "--realtime", "--settle"],
            check=True, stdout=subprocess.DEVNULL, env=case_env,
        )
        assert snap.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{label} PNG invalid"
        return json.loads(tree.read_text()), json.loads(status.read_text())

    # Device administration through the real registry query/commands.
    devices, devices_status = run_case("devices", "2.0")
    assert not devices.get("warnings"), f"devices tree warnings: {devices.get('warnings')}"
    devices_text = json.dumps(devices, ensure_ascii=False)
    for key in ["devices-ready", "d5-devices-summary", "d5-device-row-0", "d5-device-detail",
                "d5-device-rename-input", "d5-device-notes-input", "d5-device-rename-button",
                "d5-device-revoke-button"]:
        assert key in devices_text, f"devices tree missing {key}"
    assert "Phone Renamed" in devices_text, "real rename did not reach the device list"
    assert "revoked history" in devices_text, "real revoke did not reach the device list"
    assert devices_status.get("phase") == "stopped"
    assert devices_status.get("bridge_joined") is True
    assert devices_status.get("tasks_stopped") is True

    # Gateway page with real typed provider error and no fabricated running state.
    gateway, gateway_status = run_case("gateway", "3.0")
    assert not gateway.get("warnings"), f"gateway tree warnings: {gateway.get('warnings')}"
    gateway_text = json.dumps(gateway, ensure_ascii=False)
    for key in ["gateway-page", "gateway-ready", "d5-gateway-summary", "d5-gateway-counters",
                "d5-gateway-recovery", "d5-gateway-start-wireguard", "d5-gateway-stop-wireguard"]:
        assert key in gateway_text, f"gateway tree missing {key}"
    if has_bundled_sidecar:
        assert "WireGuard peer state not initialized" in gateway_text, \
            "packaged Gateway start did not invoke the bundled sidecar and surface its typed error"
        assert "gateway host program is not configured" not in gateway_text, \
            "packaged Gateway start ignored its bundled sidecar"
    else:
        assert "gateway host program is not configured" in gateway_text, \
            "real Gateway start did not surface the typed provider error"
    assert "health=running" not in gateway_text, "Gateway status fabricated running state"
    assert gateway_status.get("phase") == "stopped"

    # Setup with real CA, real peer add and one-time delivery hidden by default.
    hidden, hidden_status = run_case("peer-hidden", "5.9")
    assert not hidden.get("warnings"), f"peer-hidden tree warnings: {hidden.get('warnings')}"
    hidden_text = json.dumps(hidden, ensure_ascii=False)
    for key in ["setup-page", "setup-ready", "d5-ca-card", "d5-ca-show", "d5-ca-copy",
                "d5-ca-clear", "d5-peer-card", "d5-peer-name-input", "d5-peer-add-button",
                "d5-peer-0", "d5-peer-secret-status"]:
        assert key in hidden_text, f"peer-hidden tree missing {key}"
    assert "Phone Release" in hidden_text, "real peer add did not reach the peer list"
    assert "one-time delivery ready" in hidden_text, "one-time delivery was not received"
    assert "d5-peer-config-text" not in hidden_text, "hidden peer config was rendered"
    assert "d5-peer-qr-svg" not in hidden_text, "hidden peer QR was rendered"
    assert "PrivateKey" not in hidden_text, "hidden tree leaked a private key"
    assert "PrivateKey" not in json.dumps(hidden_status)

    # Explicit show renders the one-time config; this capture is scratch only
    # (never written into evidence/out) and is deleted by the temp dir.
    revealed, revealed_status = run_case("peer-revealed", "6.3", capture=False)
    revealed_text = json.dumps(revealed, ensure_ascii=False)
    assert "d5-peer-config-text" in revealed_text, "explicit show did not render config"
    assert "PrivateKey" in revealed_text, "explicit show did not expose the real config"
    assert "d5-peer-config-text" in revealed_text
    assert "PrivateKey" not in json.dumps(revealed_status), "status leaked a private key"

    # Clear before capture: final evidence tree is clean and secret is hidden.
    final, final_status = run_case("final", "7.1")
    assert not final.get("warnings"), f"final tree warnings: {final.get('warnings')}"
    final_text = json.dumps(final, ensure_ascii=False)
    assert "setup-page" in final_text, "final tree left the Setup page"
    assert "d5-peer-0" in final_text, "peer list missing after clear"
    assert "Phone Release" in final_text
    assert "d5-peer-config-text" not in final_text, "config remained after clear"
    assert "d5-peer-qr-svg" not in final_text, "QR remained after clear"
    assert "PrivateKey" not in final_text, "final tree leaked a private key"
    assert "not revealed" in final_text, "final secret status was not hidden"
    status_text = (out / "final-status.json").read_text()
    assert "PrivateKey" not in status_text, "final status leaked a private key"
    assert final_status.get("phase") == "stopped"
    assert final_status.get("bridge_joined") is True
    assert final_status.get("tasks_stopped") is True
    assert final_status.get("bridge_closed") is True
    assert final_status.get("window_width", 0) <= 920.5

    # Navigation after cleanup also has no secret in the tree.
    navigated, navigated_status = run_case("navigated", "7.9")
    navigated_text = json.dumps(navigated, ensure_ascii=False)
    assert "PrivateKey" not in navigated_text
    assert navigated_status.get("route") == "traffic", "navigation to Traffic did not happen"
    assert "traffic-empty" in navigated_text or "traffic-ready" in navigated_text, \
        "navigation to Traffic did not load the page"
    assert navigated_status.get("bridge_closed") is True

    # Final evidence must not contain any private-key material.
    for path in out.iterdir():
        if path.suffix in {".json", ".png"}:
            data = path.read_bytes()
            assert b"PrivateKey" not in data, f"evidence {path.name} leaked a private key"
    print(f"D5 headless gate ok: {out}/devices-tree.json, {out}/gateway-tree.json, "
          f"{out}/peer-hidden-tree.json, {out}/final-tree.json + png/status")
PY
