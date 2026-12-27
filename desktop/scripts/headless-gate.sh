#!/usr/bin/env bash
# Deterministic headless regression gate for the PB2-D3 Rune production shell
# backed by the real proxybot-engine runtime/profile lease on a temporary profile.
# Usage: headless-gate.sh <shell-binary> [out-dir]
set -euo pipefail
BIN="${1:?usage: headless-gate.sh <shell-binary> [out-dir]}"
OUT_IN="${2:-desktop/artifacts/headless-gate}"
mkdir -p "$OUT_IN"
OUT="$(cd "$OUT_IN" && pwd)"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
python3 -I - "$BIN" "$OUT" "$ROOT" <<'PY'
import json, os, pathlib, socket, sqlite3, subprocess, sys, tempfile
bin_path, out, root = sys.argv[1:4]
out = pathlib.Path(out)
script = pathlib.Path(root) / "desktop/scripts/headless-script.json"

def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port

env = dict(os.environ)
env["PB2_BRIDGE_REFRESH_DELAY_MS"] = "0"
env["PB2_SPIKE_HEARTBEAT_MS"] = "0"
env["PB2_WORKER_EVENT_REFRESH_MS"] = "10"
env["PB2_BIND_LOOPBACK"] = "1"
env["PB2_PROXY_PORT"] = str(free_port())
env["PB2_TRANSPARENT_PORT"] = str(free_port())
env.pop("PB2_DATA_DIR", None)
env.pop("PROXYBOT_DATA_DIR", None)
base = ["--size", "920x720", "--scale", "1", "--theme", "light", "--realtime"]

with tempfile.TemporaryDirectory(prefix="proxybot-headless-gate-") as tmp:
    profile = pathlib.Path(tmp) / "profile"
    env["PB2_DATA_DIR"] = str(profile)
    # Bootstrap the real engine schema/CA in the temporary profile, then seed
    # 10,000 metadata-only SQLite rows for the virtual-list/clear interactions.
    subprocess.run([bin_path, "--snap", str(pathlib.Path(tmp) / "seed.png"),
                    "--tree", str(pathlib.Path(tmp) / "seed-tree.json"),
                    *base, "--at", "0.8", "--settle"], check=True, stdout=subprocess.DEVNULL, env=env)
    conn = sqlite3.connect(profile / "history.sqlite")
    rows = []
    for i in range(10_000):
        rows.append((1000 + i, "local_proxy", "unknown", "unknown", "http",
                     "GET" if i % 3 == 0 else "POST",
                     "api.fixture.invalid" if i % 2 == 0 else "cdn.fixture.invalid",
                     f"/item/{i}", 404 if i % 11 == 0 else 200, (i % 97) + 3,
                     "[]", None, 0, "[]", None, 0))
    conn.executemany(
        "INSERT INTO requests (ts, source_type, identity_source, confidence, scheme, method, host, path, status, duration_ms, req_headers, req_body, req_truncated, resp_headers, resp_body, resp_truncated) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        rows,
    )
    conn.commit()
    conn.close()
    subprocess.run([bin_path, "--snap", str(out / "light.png"), "--tree", str(out / "light-tree.json"),
                    *base, "--at", "0.6", "--settle"], check=True, stdout=subprocess.DEVNULL, env=env)
    subprocess.run([bin_path, "--script", str(script), "--snap", str(out / "script-setup.png"),
                    "--tree", str(out / "script-setup-tree.json"), *base, "--at", "2.25", "--settle"],
                   check=True, stdout=subprocess.DEVNULL, env=env)
    subprocess.run([bin_path, "--script", str(script), "--snap", str(out / "script-final.png"),
                    "--tree", str(out / "script-final-tree.json"), *base, "--at", "4.0", "--settle"],
                   check=True, stdout=subprocess.DEVNULL, env=env)
lt = json.loads((out / "light-tree.json").read_text())
st = json.loads((out / "script-setup-tree.json").read_text())
ft = json.loads((out / "script-final-tree.json").read_text())
ls = (out / "light-tree.json").read_text()
ss = (out / "script-setup-tree.json").read_text()
fs = (out / "script-final-tree.json").read_text()
for tree, name in [(lt, "light"), (st, "setup"), (ft, "final")]:
    assert not tree.get("warnings"), f"{name} tree has warnings: {tree.get('warnings')}"
    assert len(tree.get("elements", [])) > 20, f"{name} tree too small"
for key in ["app-root", "app-header", "theme-toggle", "copy-diagnostics-button", "quit-button",
            "nav-traffic", "nav-devices", "nav-gateway", "nav-setup", "bridge-toolbar",
            "refresh-button", "cancel-button", "disconnect-button", "reconnect-button",
            "draft-input", "copy-button", "paste-button", "rows-scroll", "row-0", "bridge-status"]:
    assert key in ls, f"light tree missing {key}"
assert "中文" in ls and "你好，ProxyBot！" in ls, "light tree missing Chinese text"
assert "traffic-ready" in ls, "real engine snapshot was not ready for light tree"
assert "设置与诊断" in ss and "diagnostics-card" in ss, "setup navigation/diagnostics card missing at 2.25s"
assert "Setup · 设置与诊断" in ss, "setup page title missing"
assert "profile=profile" in ss or "profile=" in ss, "real profile summary missing"
assert "proxybot-engine" in ss, "real engine backend marker missing in diagnostics summary"
assert "脚本输入：你好 Rune" in fs, "scripted Chinese typing did not reach draft"
assert "中文IME提交" in fs, "scripted IME preedit/commit did not reach draft"
assert "粘贴脚本文本" in fs, "scripted paste did not reach draft"
assert "流量已清除" in fs and "traffic-empty" in fs, "danger confirm did not clear to empty state"
assert "confirm-modal" not in fs, "confirmation modal should close after confirm"
assert "toast-stack" in fs, "toast stack missing after operations"
assert '"key": "row-0"' not in fs, "row-0 should be gone after clear"
for name in ["light.png", "script-setup.png", "script-final.png"]:
    png = out / name
    assert png.is_file() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n", f"{name} missing/invalid"
print(f"headless gate ok: {out}/light.png, {out}/script-setup.png, {out}/script-final.png + trees")
PY
