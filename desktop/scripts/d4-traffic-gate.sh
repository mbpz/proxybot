#!/usr/bin/env bash
# D4 functional headless gate: real engine temp profile, typed traffic filters,
# detail on-demand, pause/resume, older pagination, explicit HAR export, narrow window.
# Usage: d4-traffic-gate.sh <shell-binary> [out-dir]
set -euo pipefail
BIN="${1:?usage: d4-traffic-gate.sh <shell-binary> [out-dir]}"
OUT_IN="${2:-desktop/artifacts/d4-traffic-gate}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
python3 -I - "$BIN" "$OUT" "$ROOT" <<'PY'
import json, os, pathlib, socket, sqlite3, subprocess, sys, tempfile
bin_path, out, root = sys.argv[1:4]
out = pathlib.Path(out)
narrow_script = pathlib.Path(root) / "desktop/scripts/d4-traffic-narrow-script.json"

def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port

base = ["--size", "920x720", "--scale", "1", "--theme", "light"]

with tempfile.TemporaryDirectory(prefix="proxybot-d4-gate-") as tmp:
    tmp = pathlib.Path(tmp)
    profile = tmp / "profile"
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
        "PB2_TRAFFIC_PAGE_LIMIT": "5",
    })
    # Bootstrap real engine SQLite schema/CA in the temp profile.
    subprocess.run([bin_path, "--snap", str(tmp / "seed.png"),
                    "--tree", str(tmp / "seed.json"), *base, "--at", "0.2", "--settle"],
                   check=True, stdout=subprocess.DEVNULL, env=env)
    conn = sqlite3.connect(profile / "history.sqlite")
    rows = []
    for i in range(40):
        method = "GET" if i % 3 == 0 else ("POST" if i % 3 == 1 else "PUT")
        host = "api.example.test" if i % 2 == 0 else "cdn.example.test"
        path = f"/v1/items/{i}?token=D4-GATE-PATH-SECRET" if i == 10 else f"/v1/items/{i}"
        status = 404 if i % 7 == 0 else 200
        source = "gateway" if i % 4 == 0 else "local_proxy"
        app = "WeChat" if i % 2 == 0 else "Douyin"
        rows.append((10_000 + i, "192.168.1.10" if source == "local_proxy" else "10.7.0.2",
                     source, "unknown", "confirmed" if source == "gateway" else "unknown",
                     "http", method, host, path, status, 5 + i,
                     "[]", None, 0, "[]", None, 0, app, "rule"))
    conn.executemany(
        "INSERT INTO requests (ts, client_ip, source_type, identity_source, confidence, scheme, method, host, path, status, duration_ms, req_headers, req_body, req_truncated, resp_headers, resp_body, resp_truncated, app, app_source) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        rows,
    )
    conn.commit()
    conn.close()

    def run_case(label, size):
        script = narrow_script if label == "narrow" else pathlib.Path(root) / "desktop/scripts/d4-traffic-script.json"
        status = out / f"{label}-status.json"
        env_case = dict(env)
        env_case["PB2_SPIKE_STATUS_FILE"] = str(status)
        snap = out / f"{label}.png"
        tree = out / f"{label}-tree.json"
        subprocess.run(
            [bin_path, "--script", str(script), "--snap", str(snap), "--tree", str(tree),
             "--size", size, "--scale", "1", "--theme", "light",
             "--at", "4.0", "--realtime", "--settle"],
            check=True, stdout=subprocess.DEVNULL, env=env_case,
        )
        assert snap.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{label} PNG invalid"
        return json.loads(tree.read_text()), json.loads(status.read_text())

    tree, status = run_case("regular", "920x720")
    assert not tree.get("warnings"), f"D4 tree warnings: {tree.get('warnings')}"
    text = json.dumps(tree, ensure_ascii=False)
    for key in [
        "traffic-ready", "traffic-filter-q", "traffic-filter-host",
        "traffic-filter-path", "traffic-filter-app", "traffic-filter-method",
        "traffic-filter-status", "traffic-filter-source", "traffic-apply-filter",
        "traffic-reset-filter", "traffic-refresh-button", "traffic-pause-toggle",
        "traffic-load-older-button", "traffic-export-har-button", "rows-scroll",
        "row-0", "traffic-export-panel", "traffic-export-summary",
        "traffic-export-preview", "traffic-copy-har-button",
    ]:
        assert key in text, f"D4 tree missing {key}"
    assert "api.example.test" in text, "filtered host rows missing"
    assert "WeChat" in text, "app metadata row missing"
    assert "真实 Engine 流量" in text, "real engine traffic banner missing"
    assert "traffic-detail" not in text, "detail should be closed before capture"
    assert "D4-GATE-PATH-SECRET" not in text, "summary tree leaked path token"
    # Status JSON: no filter value/content/secrets, bounded counters, export active.
    status_text = (out / "regular-status.json").read_text()
    assert "api.example" not in status_text, "filter query leaked into status"
    assert "D4-GATE-PATH-SECRET" not in status_text, "path secret leaked into status"
    assert status.get("backend") == "proxybot-engine"
    assert status.get("traffic_filter_active") is True
    assert status.get("traffic_paused") is False
    # Headless process exit runs quit/sensitive cleanup: the explicitly shown
    # export panel remains in the capture frame, while status clears export
    # content/flags and never contains HAR/filter data.
    assert status.get("traffic_export_active") is False
    assert status.get("traffic_export_bytes") == 0
    assert status.get("traffic_loaded_rows", 0) <= 128
    assert status.get("traffic_detail_cache_entries") == 0
    assert status.get("traffic_live_filtered", 0) == 0
    assert status.get("bridge_joined") is True and status.get("tasks_stopped") is True
    assert status.get("phase") == "stopped"

    narrow_tree, narrow_status = run_case("narrow", "640x520")
    assert not narrow_tree.get("warnings"), f"narrow tree warnings: {narrow_tree.get('warnings')}"
    narrow_text = json.dumps(narrow_tree, ensure_ascii=False)
    for key in [
        "traffic-ready", "traffic-filter-q", "traffic-filter-host",
        "traffic-apply-filter", "traffic-refresh-button", "traffic-load-older-button",
        "traffic-pause-toggle", "rows-scroll", "row-0",
    ]:
        assert key in narrow_text, f"narrow tree missing {key}"
    assert "api.example.test" in narrow_text
    assert narrow_status.get("window_width", 0) <= 640.5
    print(f"D4 traffic gate ok: {out}/regular.png, {out}/narrow.png + trees/status")
PY
